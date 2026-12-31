// What the app says of a team's encryption (0152, Turning it on; Servers without it, and restores): the server's word
// against what this device knows, and why the account opens or sends nothing of the team now.

use std::collections::HashSet;

use tablepro_keys::encoding::TeamId;
use tablepro_keys::scope_key::Start;
use tablepro_storage::{TeamLibraryItem, TeamLibraryKind};

use super::super::library_seal::{
    CAPABILITY, ROTATION_DUE, SERVER_TOO_OLD, is_marker, is_sealed_body, is_team_data, pinned,
};
use super::super::{ServiceMode, ServiceSync, begin, sealed};
use super::convert::lists;
use super::{library_kind, rotation_due};
use crate::api::error::SyncError;
use crate::api::ids::{RecordKey, ScopeName};
use crate::api::key_flows::{KeyState, LockCause};
use crate::api::scopes::{LibraryInfo, LibraryState, ScopesBody};
use crate::api::state::{BaseRow, HeldReason, HeldRow, PushWait, Row, RowRange, Table};
use crate::api::team_encryption::{TeamAccess, TeamEncryption};
use crate::api::team_library::{LibraryPlace, TeamLibraryError};
use crate::api::transport::TransportError;

// The person has not said yet whether this account takes the data of the last one (0073), so nothing personal goes up.
const ACCOUNT_CHOICE: &str = "sync.account_choice";

fn required_after_ms(library: &LibraryInfo) -> Option<i64> {
    let at = library.required_after.as_deref()?;
    chrono::DateTime::parse_from_rfc3339(at)
        .ok()
        .map(|at| at.timestamp_millis())
}

pub(super) fn encryption_of(body: &ScopesBody, scope: ScopeName, pinned: bool) -> TeamEncryption {
    if !body.lists(CAPABILITY) {
        return if pinned {
            TeamEncryption::ServerTooOld
        } else {
            TeamEncryption::Unavailable
        };
    }
    let library = body
        .scopes
        .iter()
        .find(|info| info.scope == scope)
        .and_then(|info| info.library.as_ref());
    match library {
        Some(library) if library.state == LibraryState::Sealing => TeamEncryption::Sealing,
        Some(library) if library.state == LibraryState::Sealed => TeamEncryption::Sealed,
        _ if pinned => TeamEncryption::Undone,
        Some(library) => TeamEncryption::Off {
            required_after_ms: required_after_ms(library),
        },
        None => TeamEncryption::Unavailable,
    }
}

// A code of the last pass that the account's access now contradicts, which the next pass would take back.
pub(super) fn outdated(code: &str, access: TeamAccess) -> bool {
    match access {
        TeamAccess::Ready => {
            code == TeamLibraryError::NotConfirmed.code()
                || code == TeamLibraryError::NoTeamKey.code()
                || code == TeamLibraryError::KeyStopped.code()
                || code == TeamLibraryError::KeyEnded.code()
                || code == TeamLibraryError::UpdateNeeded.code()
                || code == ROTATION_DUE
        }
        _ => false,
    }
}

fn needs_a_person(code: &str) -> bool {
    code.starts_with("sync.team_library.")
        || [
            SERVER_TOO_OLD,
            TransportError::SeatRequired.code(),
            TransportError::FeatureRequired.code(),
            TransportError::LicenseExpired.code(),
            TransportError::DeviceRemoved.code(),
            TransportError::DeviceNotApproved.code(),
            TransportError::InteractiveSignInRequired.code(),
            TransportError::SignedOut.code(),
        ]
        .contains(&code)
}

impl ServiceSync {
    // A pinned device holds every unsealed row of a snapshot, so one the library lists as served is no loss.
    pub(super) async fn waiting_items(&self, scope: ScopeName, items: &[TeamLibraryItem]) -> Result<u32, SyncError> {
        let rows = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Held, scope))
            .await?;
        let waiting = rows.iter().filter(|row| {
            let Row::Held(HeldRow {
                key,
                reason: HeldReason::Unreadable,
                record,
            }) = row
            else {
                return false;
            };
            let (Some(kind), Some(fields)) = (key.kind.known().and_then(library_kind), &record.fields) else {
                return false;
            };
            record.deleted.is_none()
                && !is_sealed_body(fields)
                && !items
                    .iter()
                    .any(|item| item.kind == kind && item.id == key.record_id && lists(key, &item.fields, fields))
        });
        Ok(u32::try_from(waiting.count()).unwrap_or(u32::MAX))
    }

    // What a team called `sealed` still has in the clear, by what this device holds: each unsealed copy it was served, and
    // each item it knows from before with no sealed copy since. It stands with no conversion running, and after a restart.
    // A row this device opened, such as one that waits for the person, shows its fields: its floor has the sealed copy.
    pub(super) async fn items_in_the_clear(
        &self,
        scope: ScopeName,
        bases: &[(TeamLibraryKind, BaseRow)],
    ) -> Result<u32, SyncError> {
        let mut txn = begin(&self.state).await?;
        let mut clear: HashSet<RecordKey> = HashSet::new();
        let mut sealed_since: HashSet<RecordKey> = HashSet::new();
        for row in txn.scan(&RowRange::Scope(Table::Held, scope)).await? {
            let Row::Held(HeldRow { key, reason, record }) = row else {
                continue;
            };
            if !is_team_data(scope, &key.kind) || is_marker(scope, &key.kind) || record.deleted.is_some() {
                continue;
            }
            let served_sealed = record.fields.as_ref().is_some_and(is_sealed_body)
                || (reason != HeldReason::Unreadable
                    && sealed::floor(txn.as_mut(), &key)
                        .await?
                        .is_some_and(|floor| floor.copy.is_some()));
            match &record.fields {
                Some(_) if served_sealed => sealed_since.insert(key),
                Some(_) => clear.insert(key),
                None => false,
            };
        }
        for (_, base) in bases.iter().filter(|(_, base)| base.deleted.is_none()) {
            if !sealed_since.contains(&base.key) && sealed::floor(txn.as_mut(), &base.key).await?.is_none() {
                clear.insert(base.key.clone());
            }
        }
        Ok(u32::try_from(clear.len()).unwrap_or(u32::MAX))
    }

    // Before the first scopes body only a team this device saw sealed has a state.
    pub(super) async fn team_encryption(
        &self,
        body: Option<&ScopesBody>,
        scope: ScopeName,
    ) -> Result<Option<TeamEncryption>, SyncError> {
        let Some(body) = body else {
            return Ok(self.saw_sealed(scope).await?.then_some(TeamEncryption::Sealed));
        };
        let pinned = pinned(begin(&self.state).await?.as_mut(), scope).await?;
        Ok(Some(encryption_of(body, scope, pinned)))
    }

    pub(super) async fn team_access(
        &self,
        encryption: Option<TeamEncryption>,
        team: TeamId,
        rotation_due: bool,
    ) -> Result<TeamAccess, SyncError> {
        if matches!(
            encryption,
            Some(TeamEncryption::Off { .. } | TeamEncryption::Unavailable)
        ) {
            return Ok(TeamAccess::Ready);
        }
        // The server takes nothing under a version older than one this device holds back, so the team's edits wait too.
        let behind_key_change = self.keys.version_behind_key_change(team).await?;
        if self.keys.team_opens(team).await? {
            return Ok(match self.team_key_wait(team).await? {
                Some(TeamLibraryError::KeyEnded) => TeamAccess::KeyEnded,
                Some(TeamLibraryError::KeyStopped) => TeamAccess::KeyStopped,
                Some(_) => TeamAccess::RestartHeld,
                None if behind_key_change == Some(Start::Over) => TeamAccess::RestartHeld,
                None if behind_key_change == Some(Start::Next) => TeamAccess::CompareWords,
                None if self.keys.team_needs_update(team).await? => TeamAccess::UpdateNeeded,
                None if self.keys.team_rotation_blocked(team).await? => TeamAccess::RotationBlocked,
                None if rotation_due => TeamAccess::RotationDue,
                None => TeamAccess::Ready,
            });
        }
        match self.keys.key_state().await? {
            KeyState::InteractiveSignInRequired => return Ok(TeamAccess::SignInNeeded),
            KeyState::NoKeys | KeyState::NotIncluded => return Ok(TeamAccess::NoAccountKeys),
            KeyState::Unknown
            | KeyState::Approved { .. }
            | KeyState::Locked {
                cause: LockCause::UpdateNeeded,
            } => {}
            KeyState::NeedsApproval { .. } | KeyState::Locked { .. } | KeyState::NoDeviceStore => {
                return Ok(TeamAccess::ApprovalNeeded);
            }
        }
        if behind_key_change == Some(Start::Over) || matches!(self.keys.held_restart(team).await, Ok(Some(_))) {
            return Ok(TeamAccess::RestartHeld);
        }
        if behind_key_change == Some(Start::Next) {
            return Ok(TeamAccess::CompareWords);
        }
        Ok(if self.waits_only_for_update(team).await? {
            TeamAccess::UpdateNeeded
        } else if self.team_has_no_key(team).await? {
            TeamAccess::NoTeamKey
        } else {
            TeamAccess::WaitingForConfirmation
        })
    }

    // Why nothing goes up to `place` until a person does something. What passes by itself, as a network does, is no such
    // reason.
    pub(super) async fn held_up(
        &self,
        place: LibraryPlace,
        body: Option<&ScopesBody>,
    ) -> Result<Option<String>, SyncError> {
        match place {
            LibraryPlace::Personal => self.own_held_up(body).await,
            LibraryPlace::Team(team) => self.team_held_up(team, body).await,
        }
    }

    async fn team_held_up(&self, team: TeamId, body: Option<&ScopesBody>) -> Result<Option<String>, SyncError> {
        let scope = ScopeName::Team(team);
        let encryption = self.team_encryption(body, scope).await?;
        let access = match encryption {
            Some(_) => {
                let due = body.is_some_and(|body| rotation_due(body, scope));
                self.team_access(encryption, team, due).await?
            }
            None => TeamAccess::Ready,
        };
        let code = match access {
            TeamAccess::KeyEnded => TeamLibraryError::KeyEnded.code(),
            TeamAccess::KeyStopped | TeamAccess::CompareWords => TeamLibraryError::KeyStopped.code(),
            TeamAccess::RestartHeld | TeamAccess::WaitingForConfirmation => TeamLibraryError::NotConfirmed.code(),
            TeamAccess::NoTeamKey => TeamLibraryError::NoTeamKey.code(),
            TeamAccess::RotationDue => ROTATION_DUE,
            TeamAccess::RotationBlocked => TeamLibraryError::RotationBlocked.code(),
            TeamAccess::UpdateNeeded => TeamLibraryError::UpdateNeeded.code(),
            _ => {
                return Ok(self
                    .problem(scope)
                    .filter(|code| needs_a_person(code) && !outdated(code, access)));
            }
        };
        Ok(Some(code.to_owned()))
    }

    async fn own_held_up(&self, body: Option<&ScopesBody>) -> Result<Option<String>, SyncError> {
        if self.mode() != ServiceMode::Personal {
            return Ok(None);
        }
        if let Some(cause) = self.hooks.locked() {
            return Ok(Some(SyncError::Locked { cause }.code().to_owned()));
        }
        let Ok(state) = self.keys.key_state().await else {
            return Ok(None);
        };
        let code = match state {
            KeyState::Locked { cause } => SyncError::Locked { cause }.code(),
            KeyState::NeedsApproval { .. } | KeyState::NoKeys => TransportError::DeviceNotApproved.code(),
            KeyState::InteractiveSignInRequired => TransportError::InteractiveSignInRequired.code(),
            // The plan syncs no personal data, so the copy would be on this computer alone.
            KeyState::NotIncluded => TeamLibraryError::OnlyOnThisComputer.code(),
            _ if matches!(self.own_push_wait().await?, Some(PushWait::AccountChoice { .. })) => ACCOUNT_CHOICE,
            _ => {
                let info = body.and_then(|body| body.scopes.iter().find(|info| info.scope == ScopeName::Personal));
                return Ok(match info {
                    Some(info) if !info.writable => Some(TransportError::LicenseExpired.code().to_owned()),
                    Some(info) if info.approved != Some(true) => {
                        Some(TransportError::DeviceNotApproved.code().to_owned())
                    }
                    _ => None,
                });
            }
        };
        Ok(Some(code.to_owned()))
    }
}
