// Personal data arriving from iCloud or leaving for it (0054, Providers): the pass a move runs and what it reads and
// drops on the way.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};

use tablepro_records::Kind;

use super::{PassReport, ServiceMode, ServiceSync, begin, drop_personal_rows};
use crate::api::control::{MovePlan, PassReason};
use crate::api::error::SyncError;
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::state::{MovePhase, MoveRow, Provider, Row, RowKey, RowRange, Standing, StoresKindRow, Table};
use crate::moves::{Arrival, MoveFence};

impl ServiceSync {
    // Personal data arrives from another provider or from none (0054, Moving between providers): what the service file
    // kept of the personal scope while it rested is let go, its pull starts from a snapshot that meets the device's
    // records by `arrival`'s rule, and personal sync is on from then. One that fails leaves personal data resting. The
    // `moves` row holds the arrival open from the commit that lets go until the commit that ends it, so a move called
    // again after it stopped short, in this process or after a restart, goes on from the bases its first try committed
    // and a record merged then never meets the marker again.
    pub(crate) async fn run_arrival(&self, arrival: Arrival, fence: &MoveFence<'_>) -> Result<PassReport, SyncError> {
        let mut session = self.session.lock().await;
        self.check_stop()?;
        if self.policy_rests() {
            return Err(SyncError::NotAllowed {
                what: "personal data on TablePro Sync while the managed policy forbids it",
            });
        }
        // A choice that ended the moves while this one read iCloud rested personal sync already, and an arrival that goes
        // on from an open row meets no other check before the mode below turns it back on. The rest takes the session
        // lock, so it lands before this check or stops the pass after it.
        fence.check().await?;
        let from = arrival.from();
        let held = self.move_row().await?.filter(|row| row.target == Provider::Service);
        // One that went through while this one waited for the session leaves nothing to bring: letting go of its bases
        // would meet the stores again as a new arrival, and a first upload would take the server's copy over edits made
        // since.
        if held.is_some_and(|row| row.phase == MovePhase::Done) {
            return Ok(PassReport::default());
        }
        let open = held.is_some();
        // A move back that went through rests personal data here; a new arrival starts over from it. A return after
        // Off keeps what the file agreed and only holds the arrival open.
        if !open && arrival.contests() {
            self.hold_arrival_open(fence).await?;
        } else if !open {
            self.let_go_of_personal(matches!(arrival, Arrival::FirstUpload), from, fence)
                .await?;
        }
        let before = std::mem::replace(
            &mut *self.mode.lock().unwrap_or_else(PoisonError::into_inner),
            ServiceMode::Personal,
        );
        let outcome = match self
            .pass_locked(&mut session, PassReason::Person, Some(Arc::new(arrival)))
            .await
        {
            Ok(report) => self.arrived(report, fence).await,
            Err(error) => Err(error),
        };
        if outcome.is_err() {
            *self.mode.lock().unwrap_or_else(PoisonError::into_inner) = before;
            self.refresh_counts().await;
        }
        outcome
    }

    // The personal scope was pulled to the end and nothing personal is left to send, so no record goes up later without
    // the rules of the move. The row then says done until the app keeps TablePro Sync as its provider, so a move that
    // went through while the app was not watching still tells it.
    async fn arrived(&self, report: PassReport, fence: &MoveFence<'_>) -> Result<PassReport, SyncError> {
        let personal = ScopeName::Personal;
        let reached = report.reached.contains(&personal)
            && !report.pull_only
            && !report.skipped.iter().any(|(scope, _)| *scope == personal)
            && self.scope_row(personal).await?.is_some_and(|row| row.caught_up);
        if !reached || self.unsent(personal).await? != 0 {
            return Err(SyncError::MoveIncomplete);
        }
        let from = self.move_row().await?.and_then(|row| row.from);
        let mut txn = begin(&self.state).await?;
        txn.put(Row::Move(MoveRow {
            from,
            target: Provider::Service,
            phase: MovePhase::Done,
        }))
        .await?;
        let held = fence.hold().await?;
        self.check_stop()?;
        txn.commit_holding(Box::new(held)).await?;
        Ok(report)
    }

    // The app keeps the move's target as its provider: the row has told it and goes.
    pub async fn clear_done_move(&self) -> Result<(), SyncError> {
        if self.move_row().await?.is_some_and(|row| row.phase == MovePhase::Done) {
            let mut txn = begin(&self.state).await?;
            txn.delete(&RowKey::Move).await?;
            txn.commit().await?;
        }
        Ok(())
    }

    pub(crate) async fn moving(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.moving.lock().await
    }

    // How many times a provider choice ended the moves, which a move reads as it begins.
    pub(crate) fn moves_ended(&self) -> u64 {
        self.moves_ended.load(Ordering::SeqCst)
    }

    // The person chose another provider than a move's: a move begun before this commits nothing more, and personal
    // sync rests here, which ends an arrival in flight before this returns (0086).
    pub(crate) async fn end_moves(&self) {
        self.moves_ended.fetch_add(1, Ordering::SeqCst);
        self.set_mode(ServiceMode::TeamsOnly).await;
    }

    // The person chose another provider than the move's, so its row goes whatever its phase (0086).
    pub async fn drop_move(&self) -> Result<(), SyncError> {
        if self.move_row().await?.is_some() {
            let mut txn = begin(&self.state).await?;
            txn.delete(&RowKey::Move).await?;
            txn.commit().await?;
        }
        Ok(())
    }

    // The move this file holds open or done, if any. A file restored or replaced under the device holds none it can
    // act on: an old row is no consent to move again, and the refill drops it.
    pub async fn move_row(&self) -> Result<Option<MoveRow>, SyncError> {
        if self.state.opened().sync_tables == crate::api::state::SyncTrust::Refill
            && !self.stale_move_dropped.swap(true, Ordering::SeqCst)
        {
            let mut txn = begin(&self.state).await?;
            txn.delete(&RowKey::Move).await?;
            txn.commit().await?;
        }
        Ok(match begin(&self.state).await?.get(&RowKey::Move).await? {
            Some(Row::Move(row)) => Some(row),
            _ => None,
        })
    }

    // A move back to iCloud starts: until it ends, personal data rests here as on iCloud, after a restart too.
    pub(crate) async fn leave_for_icloud(&self, fence: &MoveFence<'_>) -> Result<(), SyncError> {
        let mut txn = begin(&self.state).await?;
        txn.put(Row::Move(MoveRow {
            from: Some(Provider::Service),
            target: Provider::ICloud,
            phase: MovePhase::Open,
        }))
        .await?;
        let held = fence.hold().await?;
        self.check_stop()?;
        txn.commit_holding(Box::new(held)).await?;
        Ok(())
    }

    // The move back went through: iCloud holds the personal data, which stays resting here; the row says done until the
    // app keeps iCloud as its provider.
    pub(crate) async fn left_for_icloud(&self, fence: &MoveFence<'_>) -> Result<(), SyncError> {
        self.set_mode(ServiceMode::TeamsOnly).await;
        let mut txn = begin(&self.state).await?;
        txn.put(Row::Move(MoveRow {
            from: Some(Provider::Service),
            target: Provider::ICloud,
            phase: MovePhase::Done,
        }))
        .await?;
        // What this file agreed of personal data now says nothing of the stores iCloud fills, so TablePro Sync chosen
        // later starts over, never goes on from it (0104).
        drop_personal_rows(txn.as_mut()).await?;
        let held = fence.hold().await?;
        self.check_stop()?;
        txn.commit_holding(Box::new(held)).await?;
        Ok(())
    }

    // The person keeps personal data here over a move back this file holds open: its row goes and personal sync is on
    // again. A finished one is the app's to take up, and a file with no move back is left as it is.
    pub(crate) async fn stay_over_move_back(&self, fence: &MoveFence<'_>) -> Result<(), SyncError> {
        if !self
            .move_row()
            .await?
            .is_some_and(|row| row.target == Provider::ICloud && row.phase == MovePhase::Open)
        {
            return Ok(());
        }
        let mut txn = begin(&self.state).await?;
        txn.delete(&RowKey::Move).await?;
        let held = fence.hold().await?;
        self.check_stop()?;
        txn.commit_holding(Box::new(held)).await?;
        self.set_mode(ServiceMode::Personal).await;
        Ok(())
    }

    // Personal records the person deleted on the service that this device no longer holds: what a move back to iCloud
    // may delete there. A `policy` tombstone is not one (0051, Tombstones).
    pub(crate) async fn deleted_by_the_person(&self) -> Result<Vec<RecordKey>, SyncError> {
        let scope = ScopeName::Personal;
        let rows = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Bases, scope))
            .await?;
        let held = self.personal_ids().await?;
        let mut deleted = Vec::new();
        for row in rows {
            let Row::Base(base) = row else { continue };
            let Some(kind) = base.key.kind.known() else { continue };
            if base.deleted != Some(crate::api::transport::DeletedReason::User) || kind.is_key() {
                continue;
            }
            if !held.get(&kind).is_some_and(|ids| ids.contains(&base.key.record_id)) {
                deleted.push(base.key);
            }
        }
        Ok(deleted)
    }

    // The ids each personal store holds, readable or not.
    pub(crate) async fn personal_ids(&self) -> Result<HashMap<Kind, HashSet<String>>, SyncError> {
        let scope = ScopeName::Personal;
        let mut held: HashMap<Kind, HashSet<String>> = HashMap::new();
        for adapter in self.adapters.in_scope(scope) {
            let local = adapter.records(scope).await?;
            let ids = local
                .records
                .into_iter()
                .map(|record| record.record_id)
                .chain(local.unreadable);
            held.entry(adapter.kind()).or_default().extend(ids);
        }
        Ok(held)
    }

    // What a move of personal data here takes and what stays on the device (0054, Moving between providers).
    pub(crate) async fn personal_plan(&self) -> Result<MovePlan, SyncError> {
        let categories = self.categories();
        let mut plan = MovePlan::default();
        for adapter in self.adapters.in_scope(ScopeName::Personal) {
            let kind = adapter.kind();
            let local = adapter.records(ScopeName::Personal).await?;
            // Before the keys exist nothing is sealed yet, so the secrets the move will seal read as held.
            if kind == Kind::SecretEnvelope {
                for id in &local.unreadable {
                    match categories.syncs_record(kind, id) {
                        true => plan.secrets_to_seal += 1,
                        false => plan.turned_off += 1,
                    }
                }
            }
            for record in local.records {
                let on = categories.syncs_record(kind, &record.record_id);
                match (record.standing, on, kind) {
                    (Standing::Syncs, true, Kind::SecretEnvelope) => plan.secrets_to_seal += 1,
                    (Standing::Syncs, true, _) => plan.records += 1,
                    (Standing::Syncs, false, _) => plan.turned_off += 1,
                    (Standing::LocalOnly, _, Kind::Connection) => plan.local_connections += 1,
                    (Standing::LocalOnly | Standing::Unknown, _, _) => {}
                }
            }
        }
        Ok(plan)
    }

    // The file kept this sign-in's personal bases while personal data rested, with no move back since and no restore
    // under it: TablePro Sync chosen again goes on from them rather than as a first upload (0104).
    pub(crate) async fn keeps_personal_bases(&self) -> Result<bool, SyncError> {
        if self.state.opened().sync_tables == crate::api::state::SyncTrust::Refill || self.awaits_account_choice() {
            return Ok(false);
        }
        if self.move_row().await?.is_some_and(|row| row.target == Provider::ICloud) {
            return Ok(false);
        }
        let rows = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Bases, ScopeName::Personal))
            .await?;
        Ok(rows
            .iter()
            .any(|row| matches!(row, Row::Base(base) if !base.key.kind.is_key())))
    }

    // A return after Off holds its arrival open as a first upload does, from no provider, with every row it kept.
    async fn hold_arrival_open(&self, fence: &MoveFence<'_>) -> Result<(), SyncError> {
        let mut txn = begin(&self.state).await?;
        txn.put(Row::Move(MoveRow {
            from: None,
            target: Provider::Service,
            phase: MovePhase::Open,
        }))
        .await?;
        let held = fence.hold().await?;
        self.check_stop()?;
        txn.commit_holding(Box::new(held)).await?;
        Ok(())
    }

    // Every personal row but the key objects': bases, held records, refill copies, waiting values and the batch in
    // flight, so nothing an earlier spell on TablePro Sync agreed stands in for the copy the arrival meets. A first
    // upload refills, in the same commit, each kind that lives in the personal scope alone (0066, Per-kind refills),
    // so the marks outlive a restart and a kind a team scope shares, as the envelopes, takes no refill there.
    async fn let_go_of_personal(
        &self,
        refills: bool,
        from: Option<Provider>,
        fence: &MoveFence<'_>,
    ) -> Result<(), SyncError> {
        let scope = ScopeName::Personal;
        let mut txn = begin(&self.state).await?;
        txn.put(Row::Move(MoveRow {
            from,
            target: Provider::Service,
            phase: MovePhase::Open,
        }))
        .await?;
        if refills {
            for adapter in self.adapters.in_scope(scope) {
                let kind = adapter.kind();
                if kind.is_key() || kind.scopes() != [tablepro_records::Scope::Personal] {
                    continue;
                }
                txn.put(Row::StoresKind(StoresKindRow {
                    store: adapter.store().to_owned(),
                    kind: KindName::of(kind),
                }))
                .await?;
            }
        }
        drop_personal_rows(txn.as_mut()).await?;
        let held = fence.hold().await?;
        self.check_stop()?;
        txn.commit_holding(Box::new(held)).await?;
        Ok(())
    }
}
