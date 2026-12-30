// The end of a snapshot: what it did not bring, and the cursor it commits.

use std::collections::HashMap;
use std::sync::Arc;

use tablepro_records::Kind;

use super::super::keys::Opens;
use super::super::sealed::{Place, is_sealed};
use super::super::{Adoption, PassCtx, ServiceSync, begin};
use super::Pull;
use super::commit::PageWrites;
use super::waiting::held;
use crate::api::adapter::RecordAdapter;
use crate::api::error::SyncError;
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::scopes::ScopeInfo;
use crate::api::state::{HeldReason, Row, RowRange, ScopeRow, Table};
use crate::api::transport::PulledRecord;
use crate::engine::MY_QUERIES;

impl ServiceSync {
    // Caught up: the key objects as one set, then the envelopes, then the bases the server no longer holds go, so what
    // they stood for goes up as a create. The cursor and the version in force commit together, and so do the stores
    // this snapshot was the last refill of. A refill against a new epoch adopts it only once the key objects went back.
    pub(super) async fn finish_snapshot(
        &self,
        ctx: &mut PassCtx,
        pull: &mut Pull,
        adapters: &[Arc<dyn RecordAdapter>],
        row: &mut ScopeRow,
        info: &ScopeInfo,
    ) -> Result<(), SyncError> {
        let mut writes = PageWrites::default();
        let mut keys = std::mem::take(&mut pull.held_keys);
        self.take_read_now(pull, &mut keys, &mut writes).await?;
        if !keys.is_empty() {
            pull.in_force = self.arrive_set(pull.scope, keys).await?;
        }
        // Versions only move forward: a snapshot that served no key object leaves the one in force as it was.
        pull.in_force = pull.in_force.max(row.key_version);
        let mut opened = Vec::new();
        for record in std::mem::take(&mut pull.held_envelopes) {
            let key = RecordKey::new(pull.scope, record.kind.clone(), record.record_id.clone());
            if !pull.can_open {
                writes.held.push(held(HeldReason::AwaitingDeviceApproval, key, record));
                continue;
            }
            match self.envelope_opens(pull.scope, &record, None).await? {
                Opens::Taken => opened.push(record),
                Opens::Refused => writes.held.push(held(HeldReason::Unreadable, key, record)),
                Opens::Waits => writes.held.push(held(HeldReason::AwaitingDeviceApproval, key, record)),
            }
        }
        // A record changed while the snapshot paged comes again in the changes after its mark: its last copy is the
        // one that counts, judged once against the floor.
        let mut last: HashMap<(String, String), usize> = HashMap::new();
        let buffered = std::mem::take(&mut pull.held_sealed);
        for (index, record) in buffered.iter().enumerate() {
            last.insert((record.kind.as_str().to_owned(), record.record_id.clone()), index);
        }
        let sealed: Vec<(PulledRecord, Place)> = buffered
            .into_iter()
            .enumerate()
            .filter(|(index, record)| {
                last.get(&(record.kind.as_str().to_owned(), record.record_id.clone())) == Some(index)
            })
            .map(|(_, record)| (record, Place::Snapshot))
            .collect();
        self.take_sealed(pull, adapters, sealed, &mut writes, &mut opened)
            .await?;
        // Before approval a personal pull serves key objects only: it settles no base or store, and leaves the refill
        // open.
        let whole = (pull.scope != ScopeName::Personal || info.approved == Some(true)) && !pull.keys_only;
        if whole {
            self.refill_from_floors(pull, adapters, &mut writes).await?;
        }
        self.settle_all(pull, adapters, opened, &mut writes).await?;
        ctx.report.store_refused.extend(writes.refused.iter().cloned());
        let before = row.clone();
        row.cursor.clone_from(&pull.cursor);
        row.key_version = pull.in_force;
        row.caught_up = true;
        row.read_kinds.clone_from(&pull.reading);
        if pull.older_read {
            row.older_cursor.clone_from(&pull.older_cursor);
        }
        // A refill that kept envelopes it could not check is not done for them: their store and the epoch wait for a
        // pass that can, so that pass refills them by the same rule. Only a device that could check none leaves it
        // open; envelopes that wait for a team's key are held by id, and the store settles, so its other copies stop
        // refilling.
        let refilling = pull.cut.is_some() || pull.pull_wins.contains(&Kind::SecretEnvelope);
        let unchecked = refilling
            && !pull.can_open
            && writes
                .held
                .iter()
                .any(|row| row.reason == HeldReason::AwaitingDeviceApproval);
        if whole {
            if pull.scope != ScopeName::History {
                writes.dropped = self.unseen_bases(pull).await?;
                let kept = self.unvouched_items(pull.scope, &writes.dropped).await?;
                writes.dropped.retain(|key| !kept.contains(key));
            }
            let envelopes = adapters
                .iter()
                .find(|adapter| adapter.kind() == Kind::SecretEnvelope)
                .map(|adapter| adapter.store().to_owned());
            let except = envelopes.filter(|_| unchecked);
            writes.refilled = self.settled_refills(ctx, pull.scope, except.as_deref()).await?;
            // In a history snapshot that stopped at its window this also lets go of older entries kept for the keys;
            // paging back serves them again and opens them then.
            if pull.can_open {
                let waiting = self
                    .waiting_envelopes(pull.scope, &pull.categories, pull.sealing.is_some())
                    .await?;
                writes.unheld.extend(waiting.into_iter().filter(|key| {
                    !pull
                        .seen
                        .contains(&(key.kind.as_str().to_owned(), key.record_id.clone()))
                }));
            }
            writes.undeferred.extend(self.deferred_unseen(pull).await?);
            writes.cut_short = self.removals_read_again(pull).await?;
        }
        meet_epoch(ctx, pull, row, info, whole, unchecked);
        if !writes.is_empty() || *row != before {
            self.commit_page(writes, Some(row)).await?;
        }
        if whole && !unchecked {
            ctx.snapshots_done.insert(pull.scope);
        }
        Ok(())
    }

    // A pull that read a kind to its end has settled each removal an earlier one left. A row kept past it would make the
    // person's own deletion of a query saved again later read as the pull's.
    pub(super) async fn removals_read_again(&self, pull: &Pull) -> Result<Vec<RecordKey>, SyncError> {
        let mut keys = Vec::new();
        if pull.scope == ScopeName::Personal {
            for kind in MY_QUERIES {
                if pull.reading.contains(&KindName::of(kind)) {
                    let left = self.removals_cut_short(kind).await?;
                    keys.extend(left.into_iter().map(|base| base.key));
                }
            }
        }
        Ok(keys)
    }

    // Copies a refill kept for a kind that was off, which a snapshot reading that kind no longer serves: what they
    // stood for goes up as a create, as the refill would have sent it.
    async fn deferred_unseen(&self, pull: &Pull) -> Result<Vec<RecordKey>, SyncError> {
        let rows = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Deferred, pull.scope))
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Deferred(row) => Some(row.key),
                _ => None,
            })
            .filter(|key| pull.reading.contains(&key.kind))
            .filter(|key| {
                !pull
                    .seen
                    .contains(&(key.kind.as_str().to_owned(), key.record_id.clone()))
            })
            .collect())
    }

    // A key object's base stays: the push-back judges by its epoch and revision whether a restore lost it, and the
    // key object goes back from `key_objects`, never as a create of the diff (0051, After a restore).
    async fn unseen_bases(&self, pull: &Pull) -> Result<Vec<RecordKey>, SyncError> {
        let mut txn = begin(&self.state).await?;
        let rows = txn.scan(&RowRange::Scope(Table::Bases, pull.scope)).await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Base(base) if !base.key.kind.is_key() => Some(base.key),
                _ => None,
            })
            // A pull that reads no sealed record sees none of them, and leaves their bases as they are.
            .filter(|key| pull.sealing.is_some() || !is_sealed(key.scope, &key.kind))
            .filter(|key| {
                !pull
                    .seen
                    .contains(&(key.kind.as_str().to_owned(), key.record_id.clone()))
            })
            .collect())
    }
}

// The epoch a snapshot read. A first one takes it at once, a refill once the key objects went back, and a keys-only one
// with the refill left open.
fn meet_epoch(ctx: &mut PassCtx, pull: &Pull, row: &mut ScopeRow, info: &ScopeInfo, whole: bool, unchecked: bool) {
    let epoch = ctx.body.epoch;
    if whole && !row.refill {
        row.epoch = Some(epoch);
        row.lineage.clone_from(&info.epochs);
    } else if whole && !unchecked {
        ctx.adopt.push(Adoption {
            scope: pull.scope,
            epoch,
            whole: Some(info.epochs.clone()),
        });
    } else if !whole && pull.keys_only && row.refill && row.epoch != Some(epoch) {
        ctx.adopt.push(Adoption {
            scope: pull.scope,
            epoch,
            whole: None,
        });
    }
}
