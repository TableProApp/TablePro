// Key objects of a suite this build does not know, as a pull meets them (0051, Key suites): held in the commit that moves
// the cursor past them, and judged by a snapshot once a build reads them.

use tablepro_keys::record_id::KeyRecordId;

use super::super::{ServiceSync, begin};
use super::Pull;
use super::commit::PageWrites;
use super::waiting::held;
use crate::api::error::SyncError;
use crate::api::ids::{RecordKey, ScopeName};
use crate::api::state::{HeldReason, HeldRow, Row, RowKey, StateIdentity, StateTxn};
use crate::api::transport::PulledRecord;
use crate::keys::newer_suite::{ends_by_itself, held_keys, key_id, never_deleted, waits_for_update};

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
        if record.deleted.is_some() && key_id(&key.kind, &key.record_id).is_some_and(|id| !never_deleted(&id)) {
            writes.held.retain(|row| row.key != key);
            writes.unheld.push(key);
        }
        Ok(Some(record))
    }

    // What the server no longer serves, as after a restore, still counts: this device was shown it. A session's or a
    // reset's step it no longer serves is over.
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
        let mut txn = begin(&self.state).await?;
        for row in held_keys(txn.as_mut(), pull.scope).await? {
            if !served(&pull.seen, &row.key) && over(key_id(&row.key.kind, &row.key.record_id)) {
                writes.unheld.push(row.key);
            }
        }
        Ok(())
    }
}
