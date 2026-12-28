// Key objects of a suite this build does not know, as a pull meets them (0051, Key suites): held in the commit that moves
// the cursor past them, and judged by a snapshot once a build reads them.

use tablepro_keys::record_id::KeyRecordId;

use super::super::{ServiceSync, begin};
use super::Pull;
use super::commit::PageWrites;
use super::waiting::held;
use crate::api::error::SyncError;
use crate::api::ids::{EpochId, RecordKey, ScopeName};
use crate::api::state::{HeldReason, HeldRow, Row, RowKey, StateIdentity, StateTxn};
use crate::api::transport::PulledRecord;
use crate::keys::newer_suite::{ends_by_itself, held_keys, holds_keys_back, key_id, waits_for_update};

const LOOK_AGAIN_MS: i64 = 24 * 60 * 60 * 1000;
const LOOK_AGAIN_ASKED_MS: i64 = 60 * 1000;

#[derive(Debug, Clone, Copy)]
pub(in crate::service) struct Look {
    pub(super) at: i64,
    pub(super) epoch: EpochId,
}

// The first pull since the app started looks, and a clock set back looks again.
fn looks_again(looked: Option<i64>, now: i64, person: bool) -> bool {
    let wait = if person { LOOK_AGAIN_ASKED_MS } else { LOOK_AGAIN_MS };
    looked.is_none_or(|at| !(at..at.saturating_add(wait)).contains(&now))
}

// An honest restore drops what is newer than its backup until the device that wrote it puts it back, so the first
// snapshot of a refill against a new epoch ends no hold. A locked account's refill stays open, so a later one of it does.
pub(super) fn ends_holds(refill: bool, looked: Option<Look>, now: Look, person: bool) -> bool {
    !refill || looked.is_some_and(|before| before.epoch == now.epoch && looks_again(Some(before.at), now.at, person))
}

// Every key kind is create-only, so nothing served later stands in for the object the flows applied at its id.
async fn applied_at(txn: &mut dyn StateTxn, key: &RecordKey) -> Result<bool, SyncError> {
    let id = RowKey::KeyObject(key.scope, key.kind.clone(), key.record_id.clone());
    Ok(matches!(txn.get(&id).await?, Some(Row::KeyObject(object)) if object.applied))
}

impl ServiceSync {
    fn waits_for_update(&self, scope: ScopeName, record: &PulledRecord) -> bool {
        match self.state.identity() {
            StateIdentity::Service { account, .. } => waits_for_update(scope, *account, record),
            StateIdentity::ICloud { .. } => false,
        }
    }

    // The rows a snapshot settles: what this build reads now, and an id the flows took an object at since.
    pub(super) async fn key_objects_read_now(&self, scope: ScopeName) -> Result<Vec<HeldRow>, SyncError> {
        let mut txn = begin(&self.state).await?;
        let mut read = Vec::new();
        for row in held_keys(txn.as_mut(), scope).await? {
            if !self.waits_for_update(scope, &row.record) || applied_at(txn.as_mut(), &row.key).await? {
                read.push(row);
            }
        }
        Ok(read)
    }

    // The record back when a flow reads it.
    pub(super) async fn hold_newer_suite(
        &self,
        writes: &mut PageWrites,
        key: RecordKey,
        record: PulledRecord,
    ) -> Result<Option<PulledRecord>, SyncError> {
        if self.waits_for_update(key.scope, &record) && !applied_at(begin(&self.state).await?.as_mut(), &key).await? {
            writes.unheld.retain(|unheld| *unheld != key);
            writes.held.push(held(HeldReason::Unreadable, key, record));
            return Ok(None);
        }
        if record.deleted.is_some() {
            writes.held.retain(|row| row.key != key);
            writes.unheld.push(key);
        }
        Ok(Some(record))
    }

    // A locked device follows its cursor past the rows it holds, so only a snapshot shows that the server serves one no
    // longer (0051, Key suites).
    pub(super) async fn held_keys_due(
        &self,
        scope: ScopeName,
        looked: Option<Look>,
        now: Look,
        person: bool,
    ) -> Result<bool, SyncError> {
        if !looks_again(looked.map(|before| before.at), now.at, person) {
            return Ok(false);
        }
        holds_keys_back(begin(&self.state).await?.as_mut(), scope).await
    }

    // What this build reads now counts though the server no longer serves it, as after a restore: this device was shown
    // it, and the flows check it as any other. A session's or a reset's step it no longer serves is over. What no build
    // here reads ends with the serving, since nothing else tells one the server made up from a key of the account.
    pub(super) async fn take_read_now(
        &self,
        pull: &mut Pull,
        keys: &mut Vec<PulledRecord>,
        writes: &mut PageWrites,
    ) -> Result<(), SyncError> {
        let served = |seen: &std::collections::HashSet<(String, String)>, key: &RecordKey| {
            seen.contains(&(key.kind.as_str().to_owned(), key.record_id.clone()))
        };
        let over = |id: Option<KeyRecordId>| id.is_some_and(|id| ends_by_itself(&id));
        for row in std::mem::take(&mut pull.read_now) {
            if !served(&pull.seen, &row.key) && !over(key_id(&row.key.kind, &row.key.record_id)) {
                keys.push(row.record);
            }
            writes.unheld.push(row.key);
        }
        if !pull.ends_holds {
            return Ok(());
        }
        let mut txn = begin(&self.state).await?;
        for row in held_keys(txn.as_mut(), pull.scope).await? {
            if !served(&pull.seen, &row.key) {
                writes.unheld.push(row.key);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{LOOK_AGAIN_ASKED_MS, LOOK_AGAIN_MS, Look, ends_holds, looks_again};
    use crate::api::ids::EpochId;

    #[test]
    fn a_held_key_is_looked_for_on_the_first_pull_then_daily_and_sooner_when_a_person_asks() {
        let at = 1_000_000;
        assert!(looks_again(None, at, false));
        assert!(!looks_again(Some(at), at, false));
        assert!(!looks_again(Some(at), at + LOOK_AGAIN_MS - 1, false));
        assert!(looks_again(Some(at), at + LOOK_AGAIN_MS, false));
        assert!(!looks_again(Some(at), at + LOOK_AGAIN_ASKED_MS - 1, true));
        assert!(looks_again(Some(at), at + LOOK_AGAIN_ASKED_MS, true));
        assert!(looks_again(Some(at), at - 1, false));
    }

    #[test]
    fn the_first_snapshot_of_a_refill_ends_no_hold_and_a_later_look_does() {
        let look = |at, epoch| Look {
            at,
            epoch: EpochId(uuid::Uuid::from_u128(epoch)),
        };
        let first = look(1_000_000, 2);
        let day = look(first.at + LOOK_AGAIN_MS, 2);
        let minute = look(first.at + LOOK_AGAIN_ASKED_MS, 2);

        assert!(ends_holds(false, None, first, false));
        assert!(!ends_holds(true, None, first, true));
        assert!(!ends_holds(true, Some(look(1, 1)), first, true));
        assert!(!ends_holds(true, Some(first), minute, false));
        assert!(ends_holds(true, Some(first), minute, true));
        assert!(ends_holds(true, Some(first), day, false));
    }
}
