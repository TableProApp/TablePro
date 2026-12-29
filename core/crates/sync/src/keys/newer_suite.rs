// Key objects of a suite this build does not know (0051, Key suites). The pull keeps each in `held`, since `key_objects`
// holds only what parses, and reads it again once a build knows the suite. Nothing here can check one, so it never comes
// in force and never changes a pin or a version: it only stops this device from writing under a key it may replace.

use tablepro_keys::KeysError;
use tablepro_keys::body::KeyObject;
use tablepro_keys::encoding::{AccountId, KeyDeviceId, KeyPurpose, SUITE, TeamId, Version, WrapPurpose};
use tablepro_keys::record_id::{KeyKind, KeyRecordId};
use tablepro_keys::wrap::Recipient;

use super::KeyService;
use crate::api::error::SyncError;
use crate::api::ids::{KindName, ScopeName};
use crate::api::state::{HeldRow, Row, RowRange, StateTxn, Table};
use crate::api::transport::PulledRecord;

// `tp` and a number: any other name is a malformed object, not one an update reads.
fn suite_number(suite: &str) -> Option<u16> {
    let digits = suite.strip_prefix("tp")?;
    if digits.starts_with('0') || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn of_newer_suite(record: &PulledRecord) -> bool {
    let Some(text) = record.fields_json.as_deref().filter(|_| record.deleted.is_none()) else {
        return false;
    };
    matches!(
        KeyObject::parse(record.kind.as_str(), &record.record_id, text.as_bytes()),
        Err(KeysError::Suite { found }) if suite_number(&found) > suite_number(SUITE)
    )
}

pub(crate) fn key_id(kind: &KindName, record_id: &str) -> Option<KeyRecordId> {
    KeyRecordId::parse(KeyKind::parse(kind.as_str()).ok()?, record_id).ok()
}

// Whether the id is one the scope holds, as the flows check of an object they read.
fn belongs(id: &KeyRecordId, scope: ScopeName, me: AccountId) -> bool {
    match scope {
        ScopeName::Team(team) => match id {
            KeyRecordId::Member { .. } => true,
            KeyRecordId::Version(key) | KeyRecordId::Ring(key) => {
                key.purpose == KeyPurpose::Team && key.owner == team.0
            }
            KeyRecordId::Wrap(target) => target.purpose == WrapPurpose::Key(KeyPurpose::Team) && target.owner == team.0,
            _ => false,
        },
        ScopeName::Personal => match id {
            KeyRecordId::Member { .. } => false,
            KeyRecordId::Request { .. } | KeyRecordId::Sas { .. } => true,
            other => other.bound_account() == Some(me.0),
        },
        ScopeName::History => false,
    }
}

// A served object the pull holds for an update instead of handing it to a flow, which would refuse it.
pub(crate) fn waits_for_update(scope: ScopeName, me: AccountId, record: &PulledRecord) -> bool {
    of_newer_suite(record) && key_id(&record.kind, &record.record_id).is_some_and(|id| belongs(&id, scope, me))
}

// What only a session or a reset needs, which the server purges with no tombstone once it ended.
pub(crate) fn ends_by_itself(id: &KeyRecordId) -> bool {
    matches!(
        id.kind(),
        KeyKind::Request | KeyKind::Sas | KeyKind::Reset | KeyKind::Cancel
    )
}

// A session's steps and a cancel go with a request or a reset, which a request past its expiry no longer is.
pub(crate) fn worth_telling(row: &HeldRow, now_us: i64) -> bool {
    match key_id(&row.key.kind, &row.key.record_id).map(|id| id.kind()) {
        None | Some(KeyKind::Sas | KeyKind::Cancel) => false,
        Some(KeyKind::Request) => {
            let expires = row.record.service.as_ref().and_then(|served| served.expires_at_us);
            expires.is_none_or(|expires| now_us < expires)
        }
        Some(_) => true,
    }
}

pub(crate) async fn held_keys(txn: &mut dyn StateTxn, scope: ScopeName) -> Result<Vec<HeldRow>, SyncError> {
    let mut held = Vec::new();
    for kind in KeyKind::ALL {
        let range = RowRange::ScopeKind(Table::Held, scope, KindName::parse(kind.name())?);
        held.extend(txn.scan(&range).await?.into_iter().filter_map(|row| match row {
            Row::Held(row) => Some(row),
            _ => None,
        }));
    }
    Ok(held)
}

// Held rows a flow waits for, which only an update or a snapshot without them ends.
pub(crate) async fn holds_keys_back(txn: &mut dyn StateTxn, scope: ScopeName) -> Result<bool, SyncError> {
    Ok(held_keys(txn, scope)
        .await?
        .iter()
        .any(|row| key_id(&row.key.kind, &row.key.record_id).is_some_and(|id| !ends_by_itself(&id))))
}

// The scopes it forgot rows of. Each reads a snapshot next, which brings what the server still serves.
pub(crate) async fn forget_held_keys(
    txn: &mut dyn StateTxn,
    forgets: impl Fn(ScopeName) -> bool,
) -> Result<Vec<ScopeName>, SyncError> {
    let mut left = Vec::new();
    for row in txn.scan(&RowRange::Table(Table::Held)).await? {
        if let Row::Held(held) = &row
            && held.key.kind.is_key()
            && forgets(held.key.scope)
        {
            if !left.contains(&held.key.scope) {
                left.push(held.key.scope);
            }
            txn.delete(&row.key()).await?;
        }
    }
    Ok(left)
}

pub(crate) fn needs_update() -> SyncError {
    KeysError::Suite { found: String::new() }.into()
}

impl KeyService {
    async fn held_ids(&self, txn: &mut dyn StateTxn, scope: ScopeName) -> Result<Vec<KeyRecordId>, SyncError> {
        Ok(held_keys(txn, scope)
            .await?
            .iter()
            .filter_map(|row| key_id(&row.key.kind, &row.key.record_id))
            .collect())
    }

    // The account's keys moved on in a suite this build does not know: an account version past the one this device
    // follows, or a personal or history version past the one it holds.
    pub(crate) async fn account_needs_update(&self, txn: &mut dyn StateTxn) -> Result<bool, SyncError> {
        let ids = self.held_ids(txn, ScopeName::Personal).await?;
        if ids.is_empty() {
            return Ok(false);
        }
        let av = match self.pin(txn, self.account()).await? {
            Some(pin) => Some(pin.av),
            None => self
                .applied_objects(txn, ScopeName::Personal, KeyKind::Account)
                .await?
                .iter()
                .filter_map(|object| match object.id {
                    KeyRecordId::Account { av, .. } => Some(av),
                    _ => None,
                })
                .max(),
        };
        let personal = self
            .personal_row(txn, KeyPurpose::Personal)
            .await?
            .map(|row| row.version);
        let history = self
            .personal_row(txn, KeyPurpose::History)
            .await?
            .map(|row| row.version);
        // With no key of the account held, its certificates alone say whether this device can follow it.
        let past = |purpose: KeyPurpose, version: Version| {
            let held = match purpose {
                KeyPurpose::Personal => personal,
                KeyPurpose::History => history,
                KeyPurpose::Team => return false,
            };
            if held.is_none() {
                av.is_none()
            } else {
                Some(version) > held
            }
        };
        Ok(ids.iter().any(|id| match id {
            KeyRecordId::Account { av: newer, .. }
            | KeyRecordId::Device { av: newer, .. }
            | KeyRecordId::Recovery { av: newer, .. } => Some(*newer) > av,
            KeyRecordId::Version(key) | KeyRecordId::Ring(key) => past(key.purpose, key.version),
            KeyRecordId::Wrap(target) => match target.purpose {
                WrapPurpose::Key(purpose) => past(purpose, target.version),
                WrapPurpose::Account | WrapPurpose::Trust => Some(target.version) > av,
            },
            _ => false,
        }))
    }

    // The team's key moved on in such a suite, or this account's own keys did, which its wraps are sealed to.
    pub(crate) async fn needs_newer_suite(&self, txn: &mut dyn StateTxn, team: TeamId) -> Result<bool, SyncError> {
        if self.account_needs_update(txn).await? {
            return Ok(true);
        }
        let ids = self.held_ids(txn, ScopeName::Team(team)).await?;
        if ids.is_empty() {
            return Ok(false);
        }
        let held = self.load_team(txn, team).await?.row().map(|row| row.version);
        let av = self.pin(txn, self.account()).await?.map(|pin| pin.av);
        let me = Recipient::Account(self.account());
        Ok(ids.iter().any(|id| match id {
            KeyRecordId::Version(key) | KeyRecordId::Ring(key) => Some(key.version) > held,
            KeyRecordId::Wrap(target) => {
                Some(target.version) > held || (target.recipient == me && Some(target.version) == held)
            }
            KeyRecordId::Member { account, av: newer } => {
                *account == self.account() && av.is_some_and(|av| *newer > av)
            }
            _ => false,
        }))
    }

    // The accounts whose newest certificate in the team is one this build cannot read.
    pub(crate) async fn members_past_this_suite(
        &self,
        txn: &mut dyn StateTxn,
        team: TeamId,
    ) -> Result<Vec<AccountId>, SyncError> {
        let scope = ScopeName::Team(team);
        let ids = self.held_ids(txn, scope).await?;
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let read = self.held_objects(txn, scope, KeyKind::Member).await?;
        let newest = |account: AccountId| {
            read.iter()
                .filter_map(|held| match held.object.id {
                    KeyRecordId::Member { account: of, av } if of == account => Some(av),
                    _ => None,
                })
                .max()
        };
        Ok(ids
            .iter()
            .filter_map(|id| match id {
                KeyRecordId::Member { account, av } if Some(*av) > newest(*account) => Some(*account),
                _ => None,
            })
            .collect())
    }

    pub(crate) async fn check_account_suite(&self, txn: &mut dyn StateTxn) -> Result<(), SyncError> {
        if self.account_needs_update(txn).await? {
            return Err(needs_update());
        }
        Ok(())
    }

    // The devices of the account whose certificate this build cannot read, which a rotation from here leaves out.
    pub(crate) async fn devices_past_this_suite(&self, txn: &mut dyn StateTxn) -> Result<Vec<KeyDeviceId>, SyncError> {
        let av = self.pin(txn, self.account()).await?.map(|pin| pin.av);
        let mut devices: Vec<KeyDeviceId> = Vec::new();
        for id in self.held_ids(txn, ScopeName::Personal).await? {
            if let KeyRecordId::Device {
                key_device, av: held, ..
            } = id
                && Some(held) >= av
                && !devices.contains(&key_device)
            {
                devices.push(key_device);
            }
        }
        Ok(devices)
    }

    // Before a replace, which keeps every device it can.
    pub(crate) async fn check_device_suites(&self, txn: &mut dyn StateTxn) -> Result<(), SyncError> {
        if self.devices_past_this_suite(txn).await?.is_empty() {
            Ok(())
        } else {
            Err(needs_update())
        }
    }

    // Before a team key write: a key of the team wrapped to a certificate one of `accounts` left would lock them out.
    pub(crate) async fn check_team_suite(
        &self,
        txn: &mut dyn StateTxn,
        team: TeamId,
        accounts: &[AccountId],
    ) -> Result<(), SyncError> {
        if self.needs_newer_suite(txn, team).await?
            || self
                .members_past_this_suite(txn, team)
                .await?
                .iter()
                .any(|account| accounts.contains(account))
        {
            return Err(needs_update());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::suite_number;

    #[test]
    fn only_a_number_after_tp_names_a_suite() {
        assert_eq!(suite_number("tp1"), Some(1));
        assert_eq!(suite_number("tp2"), Some(2));
        assert_eq!(suite_number("tp12"), Some(12));
        for odd in [
            "", "tp", "tp0", "tp02", "tp-2", "tp+2", "tp2 ", "TP2", "p2", "tp2a", "tp99999",
        ] {
            assert_eq!(suite_number(odd), None, "{odd:?}");
        }
    }
}
