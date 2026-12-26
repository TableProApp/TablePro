// What the app says of a team's encryption (0152, Turning it on; Servers without it, and restores): the server's word
// against what this device knows, and why the account opens or sends nothing of the team now.

use tablepro_keys::encoding::TeamId;
use tablepro_storage::TeamLibraryItem;

use super::super::library_seal::{CAPABILITY, ROTATION_DUE, is_sealed_body, pinned};
use super::super::{ServiceSync, begin};
use super::convert::lists;
use super::library_kind;
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::key_flows::KeyState;
use crate::api::scopes::{LibraryInfo, LibraryState, ScopesBody};
use crate::api::state::{HeldReason, HeldRow, Row, RowRange, Table};
use crate::api::team_encryption::{TeamAccess, TeamEncryption};
use crate::api::team_library::TeamLibraryError;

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
                || code == ROTATION_DUE
        }
        _ => false,
    }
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
        if self.keys.team_opens(team).await? {
            return Ok(if rotation_due {
                TeamAccess::RotationDue
            } else {
                TeamAccess::Ready
            });
        }
        match self.keys.key_state().await? {
            KeyState::InteractiveSignInRequired => return Ok(TeamAccess::SignInNeeded),
            KeyState::NoKeys | KeyState::NotIncluded => return Ok(TeamAccess::NoAccountKeys),
            KeyState::NeedsApproval { .. } | KeyState::Locked { .. } | KeyState::NoDeviceStore => {
                return Ok(TeamAccess::ApprovalNeeded);
            }
            KeyState::Unknown | KeyState::Approved { .. } => {}
        }
        if matches!(self.keys.held_restart(team).await, Ok(Some(_))) {
            return Ok(TeamAccess::RestartHeld);
        }
        Ok(if self.team_has_no_key(team).await? {
            TeamAccess::NoTeamKey
        } else {
            TeamAccess::WaitingForConfirmation
        })
    }
}
