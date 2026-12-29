// The status a pass leaves: its phase, what is unsynced and the counts beside it.

use std::sync::atomic::Ordering;
use std::sync::{MutexGuard, PoisonError};

use tablepro_records::Kind;

use super::{PassReport, ServiceSync, begin, sealed};
use crate::adapters::{approval, envelopes};
use crate::api::control::{SyncPhase, SyncStatus, Unsynced};
use crate::api::error::SyncError;
use crate::api::ids::{RecordKey, ScopeName};
use crate::api::state::{HeldReason, Row, RowRange, Table};
use crate::api::transport::TransportError;
use crate::engine::{Waiting, retryable};
use crate::keys::newer_suite;

impl ServiceSync {
    pub(super) fn status_lock(&self) -> MutexGuard<'_, SyncStatus> {
        self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // What the state file kept of the last pass that got through, for the status before this run's first one does.
    pub async fn read_last_synced(&self) {
        match self.state.last_synced_ms().await {
            Ok(kept) => {
                let mut status = self.status_lock();
                status.last_synced_ms = status.last_synced_ms.max(kept);
            }
            Err(error) => tracing::warn!(code = error.code(), "the last sync time was not read"),
        }
    }

    pub(super) fn set_phase(&self, phase: SyncPhase) {
        self.status_lock().phase = phase;
        if let Some(events) = &self.events {
            events.status_changed();
        }
    }

    // A journal pass diffs only what it was told of and an approval poll reads only the personal scope, so the count
    // either saw is not what waits.
    pub(super) async fn finish(&self, outcome: &Result<PassReport, SyncError>, partial: bool) {
        let counts = self.counts(Naming::Opened).await;
        if let (Ok(report), false) = (outcome, partial) {
            self.queued
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone_from(&report.queued_in);
        }
        let queued = self.queued_shown();
        let now = self.clock.now_ms();
        if outcome.is_ok()
            && let Err(error) = self.state.set_last_synced_ms(now).await
        {
            tracing::warn!(code = error.code(), "the last sync time was not kept");
        }
        let mut status = self.status_lock();
        status.last_pass_ms = Some(now);
        self.retrying
            .store(outcome.as_ref().err().is_some_and(retryable), Ordering::SeqCst);
        match outcome {
            Ok(report) => {
                status.last_synced_ms = Some(now);
                // A record the store refused is held, never dropped silently: the pass that held it says so. A server
                // that seals no personal record syncs none, and the app says it needs an update (0114, Capability).
                status.problem = if report.unsealed_server {
                    Some(TransportError::ServerTooOld.code())
                } else {
                    (!report.store_refused.is_empty()).then_some(crate::api::error::UNREADABLE)
                };
                if !partial {
                    status.queued_changes = queued;
                }
                status.phase = if report.push_wait.is_some() {
                    SyncPhase::NewIdentity
                } else if report.pull_only {
                    SyncPhase::PullOnly
                } else {
                    SyncPhase::Idle
                };
            }
            // A switch to teams-only ended the pass; the next one runs at once.
            Err(SyncError::Cancelled) if self.switching() && !self.stop.is_stopped() => {
                status.phase = SyncPhase::Idle;
            }
            Err(error) => {
                status.problem = Some(error.code());
                status.phase = if self.stop.is_stopped() {
                    SyncPhase::Off
                } else {
                    SyncPhase::Idle
                };
            }
        }
        drop(status);
        if let Ok(counts) = counts {
            let mut logged = self.waiting_logged.lock().unwrap_or_else(PoisonError::into_inner);
            counts.waiting.log(&logged);
            *logged = counts.waiting.clone();
            drop(logged);
            self.take_counts(&counts);
        }
        if let Some(events) = &self.events {
            events.status_changed();
        }
    }

    async fn counts(&self, naming: Naming) -> Result<Counts, SyncError> {
        let mut txn = begin(&self.state).await?;
        let shown = |rows: Vec<Row>| -> Vec<Row> {
            rows.into_iter()
                .filter(|row| match row {
                    Row::Held(row) => self.shows(&row.key) && !envelopes::is_landing_mark(&row.key),
                    Row::Conflict(row) => self.shows(&row.key),
                    Row::Approval(row) => self.shows(&row.key),
                    Row::Refused(row) => self.shows(&row.key),
                    _ => false,
                })
                .collect()
        };
        let held = shown(txn.scan(&RowRange::Table(Table::Held)).await?);
        let mut conflicts = shown(txn.scan(&RowRange::Table(Table::Conflicts)).await?);
        let mut approvals = shown(txn.scan(&RowRange::Table(Table::Approvals)).await?);
        let refused = shown(txn.scan(&RowRange::Table(Table::Refused)).await?);
        drop(txn);
        // What a list leaves out is not counted beside it.
        let scope = |row: &Row| match row {
            Row::Conflict(row) => Some(row.key.scope),
            Row::Approval(row) => Some(row.key.scope),
            _ => None,
        };
        let hidden = self
            .hidden_teams(conflicts.iter().chain(&approvals).filter_map(scope))
            .await?;
        for rows in [&mut conflicts, &mut approvals] {
            rows.retain(|row| scope(row).is_none_or(|scope| !hidden.contains(&scope)));
        }
        let counted = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Ok(Counts {
            held: counted(held.len()),
            conflicts: counted(conflicts.len()),
            approvals: approval::tally(approvals.iter().filter_map(|row| match row {
                Row::Approval(row) => Some(row),
                _ => None,
            })),
            unsynced: self.unsynced(&held, &refused, naming).await,
            waiting: Waiting::of(held.iter().chain(&approvals)),
        })
    }

    // Personal and history only, since Team Library words its own; a wait is kept for later and not counted.
    async fn unsynced(&self, held: &[Row], refused: &[Row], naming: Naming) -> Unsynced {
        let personal = |key: &RecordKey| matches!(key.scope, ScopeName::Personal | ScopeName::History);
        let mut unsynced = Unsynced::NONE;
        let mut copies = Vec::new();
        // One line for the keys an update reads, however many objects a change of them is.
        let mut keys = false;
        for row in held {
            let Row::Held(row) = row else { continue };
            if !personal(&row.key) {
                continue;
            }
            if row.key.kind.is_key() {
                keys |= newer_suite::worth_telling(row, self.clock.now_ms().saturating_mul(1000));
                continue;
            }
            match row.reason {
                _ if sealed::is_refused_copy(row) => copies.push(row),
                // The keys refused these, so an update would not read them.
                HeldReason::Unreadable
                    if row.record.fields.is_none()
                        || matches!(row.key.kind.known(), Some(Kind::SecretEnvelope | Kind::HistoryEntry)) =>
                {
                    unsynced.other += 1;
                }
                HeldReason::Unreadable | HeldReason::RefusedInRefill => unsynced.unreadable += 1,
                HeldReason::Collides => unsynced.other += 1,
                HeldReason::UnknownKind
                | HeldReason::AwaitingApproval
                | HeldReason::AwaitingDeviceApproval
                | HeldReason::AwaitingStore => {}
            }
        }
        unsynced.unreadable += u32::from(keys);
        for row in refused {
            if let Row::Refused(row) = row
                && personal(&row.key)
            {
                unsynced.count_refusal(&row.code);
            }
        }
        if copies.is_empty() {
            return unsynced;
        }
        match naming {
            Naming::Opened => unsynced.plus(self.refused_copies(&copies).await),
            // Opening calls no key, which could finish a cut-off Sign Out over the network; the first pass names them.
            Naming::Unnamed => Unsynced {
                other: unsynced
                    .other
                    .saturating_add(u32::try_from(copies.len()).unwrap_or(u32::MAX)),
                ..unsynced
            },
        }
    }

    // Into the status; the app hears of a change to the values waiting, whatever their count.
    fn take_counts(&self, counts: &Counts) {
        {
            let mut status = self.status_lock();
            status.held = counts.held;
            status.conflicts = counts.conflicts;
            status.unsynced = counts.unsynced;
            status.waiting_approvals = counts.approvals.records;
        }
        let changed = {
            let mut mark = self.approvals_mark.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::replace(&mut *mark, counts.approvals.mark) != counts.approvals.mark
        };
        if let (true, Some(events)) = (changed, &self.events) {
            events.approvals_changed();
        }
    }

    // The status counts from the state file as it opens, before the first pass ends.
    pub async fn read_counts(&self) {
        if let Ok(counts) = self.counts(Naming::Unnamed).await {
            self.take_counts(&counts);
        }
    }

    pub(super) async fn refresh_counts(&self) {
        if let Ok(counts) = self.counts(Naming::Opened).await {
            self.take_counts(&counts);
        }
    }
}

// Naming why a refused copy stays out opens it again under the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Naming {
    Opened,
    Unnamed,
}

struct Counts {
    held: u32,
    conflicts: u32,
    approvals: approval::Tally,
    unsynced: Unsynced,
    waiting: Waiting,
}
