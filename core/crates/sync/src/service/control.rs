// What the engine and the host call on the service: the fence, the pass and the sync control.

use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use async_trait::async_trait;

use super::{ServiceMode, ServiceSync, begin, team_library};
use crate::adapters::categories::DeviceCategories;
use crate::adapters::conflict::Conflicts;
use crate::adapters::envelopes;
use crate::api::control::{
    ConflictChoice, HeldRecord, HeldRecordReason, NewIdentityChoice, NewIdentityPlan, PassReason, RecordApproval,
    SyncCategories, SyncControl, SyncPhase, SyncStatus, TeamConflict,
};
use crate::api::error::SyncError;
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::state::{Row, RowRange, Table};
use crate::engine::{Fence, JournalEntry, Pass};

impl Fence for ServiceSync {
    fn check(&self) -> Result<(), SyncError> {
        self.check_stop()
    }
}

#[async_trait]
impl Pass for ServiceSync {
    async fn pass(&self, why: PassReason) -> Result<(), SyncError> {
        self.run_pass(why).await.map(|_| ())
    }

    fn poll_interval(&self) -> Duration {
        let secs = self
            .session
            .try_lock()
            .ok()
            .and_then(|session| session.body.as_ref().map(|body| body.poll_interval_secs))
            .unwrap_or(60);
        self.signal.pace(Duration::from_secs(secs.max(1)))
    }

    // Once the backoff ends, the retry it held runs now: still a wait until the server answers it.
    fn waiting(&self, retry_in_ms: Option<u64>) {
        let phase = match retry_in_ms {
            Some(retry_in_ms) => SyncPhase::Waiting { retry_in_ms },
            None if self.retrying.load(Ordering::SeqCst) => SyncPhase::Waiting { retry_in_ms: 0 },
            None => SyncPhase::Idle,
        };
        self.set_phase(phase);
    }
}

#[async_trait]
impl SyncControl for ServiceSync {
    fn status(&self) -> SyncStatus {
        self.status_lock().clone().shown()
    }

    async fn sync_now(&self, why: PassReason) -> Result<(), SyncError> {
        self.run_pass(why).await.map(|_| ())
    }

    // An off kind sends nothing and takes nothing; turning one on reads it again (0054, Rules for both providers).
    async fn set_categories(&self, categories: SyncCategories) -> Result<(), SyncError> {
        let categories = DeviceCategories::from(&categories);
        let changed = {
            let mut held = self.categories.lock().unwrap_or_else(PoisonError::into_inner);
            let changed = *held != categories;
            *held = categories;
            changed
        };
        if changed {
            self.journal.pass_soon(PassReason::Person);
        }
        Ok(())
    }

    // A store the app still keeps tells what its write changed, as a core store's journal does (0060).
    async fn host_changed(&self, kind: KindName, written: Vec<String>, deleted: Vec<String>) -> Result<(), SyncError> {
        let Some(kind) = kind.known() else {
            return Err(SyncError::Unknown { what: "kind" });
        };
        self.journal.changed(&[JournalEntry { kind, written, deleted }]);
        Ok(())
    }

    async fn approvals(&self) -> Result<Vec<RecordApproval>, SyncError> {
        let _session = self.session.lock().await;
        let mut waiting = self.queue().waiting().await?;
        let hidden = self
            .hidden_teams(waiting.iter().map(|approval| approval.key.scope))
            .await?;
        waiting.retain(|approval| self.shows(&approval.key) && !hidden.contains(&approval.key.scope));
        Ok(waiting)
    }

    async fn plan_new_identity(&self) -> Result<NewIdentityPlan, SyncError> {
        let _session = self.session.lock().await;
        self.plan_choice().await
    }

    async fn choose_for_new_identity(&self, choice: NewIdentityChoice, account: String) -> Result<(), SyncError> {
        self.answer_choice(choice, &account).await
    }

    async fn decide_approval(
        &self,
        key: RecordKey,
        field: String,
        seen: [u8; 32],
        approve: bool,
    ) -> Result<(), SyncError> {
        let session = self.session.lock().await;
        if !self.shows(&key) {
            return Err(SyncError::NotAllowed {
                what: "decide on personal data while TablePro Sync is not the personal provider",
            });
        }
        self.queue().decide(&key, &field, seen, approve).await?;
        self.team_decided(&key).await;
        drop(session);
        self.refresh_counts().await;
        self.decided(&key);
        Ok(())
    }

    async fn decide_record_approval(&self, key: RecordKey, seen: [u8; 32], approve: bool) -> Result<(), SyncError> {
        let session = self.session.lock().await;
        if !self.shows(&key) {
            return Err(SyncError::NotAllowed {
                what: "decide on personal data while TablePro Sync is not the personal provider",
            });
        }
        self.queue().decide_record(&key, seen, approve).await?;
        self.team_decided(&key).await;
        drop(session);
        self.refresh_counts().await;
        self.decided(&key);
        Ok(())
    }

    async fn conflicts(&self) -> Result<Vec<TeamConflict>, SyncError> {
        let _session = self.session.lock().await;
        let mut open = self.conflict_table().open().await?;
        let hidden = self
            .hidden_teams(open.iter().map(|conflict| conflict.key.scope))
            .await?;
        open.retain(|conflict| self.shows(&conflict.key) && !hidden.contains(&conflict.key.scope));
        Ok(open)
    }

    async fn resolve_conflict(&self, key: RecordKey, seen: [u8; 32], keep: ConflictChoice) -> Result<(), SyncError> {
        let session = self.session.lock().await;
        if !self.shows(&key) {
            return Err(SyncError::NotAllowed {
                what: "decide on personal data while TablePro Sync is not the personal provider",
            });
        }
        if let ScopeName::Team(_) = key.scope {
            self.finish_saves().await?;
        }
        let mine = self.team_conflict_side(&key).await?;
        // Keep Mine on a team's conflict writes what goes up, a kept password put back first: the read is taken before
        // any of it, so a policy that forbids the server refuses it with the store as it was (0055).
        let read = match (&mine, keep) {
            (Some(_), ConflictChoice::KeepMine) => Some(self.team_keep_mine().await?),
            _ => None,
        };
        if mine.is_some() {
            self.team_choosing(&key, seen, keep, read.as_ref()).await?;
        }
        let apart = match &read {
            Some(read) => self.kept_apart(&key, seen, read).await?,
            None => false,
        };
        if apart {
            drop((read, session));
            self.refresh_counts().await;
            self.decided(&key);
            return Ok(());
        }
        if let Some(read) = &read {
            let fence = team_library::TeamCommitFence(self);
            Conflicts {
                state: &self.state,
                adapters: self.decided_adapters(),
                fence: &fence,
                held: Some(Arc::clone(read) as Arc<dyn Send + Sync>),
            }
            .resolve(&key, seen, keep)
            .await?;
        } else {
            self.conflict_table().resolve(&key, seen, keep).await?;
        }
        if let Some(mine) = mine {
            self.team_resolved(&key, keep, mine, read.as_ref()).await?;
        }
        drop((read, session));
        self.refresh_counts().await;
        self.decided(&key);
        Ok(())
    }

    async fn load_older_history(&self) -> Result<bool, SyncError> {
        let _session = self.session.lock().await;
        if self.mode() == ServiceMode::TeamsOnly {
            return Ok(false);
        }
        self.load_older().await
    }

    async fn held_records(&self) -> Result<Vec<HeldRecord>, SyncError> {
        let mut txn = begin(&self.state).await?;
        let mut held: Vec<HeldRecord> = txn
            .scan(&RowRange::Table(Table::Held))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::Held(row) if !envelopes::is_landing_mark(&row.key) => Some(HeldRecord {
                    key: row.key,
                    reason: HeldRecordReason::Held(row.reason),
                }),
                _ => None,
            })
            .collect();
        held.extend(
            txn.scan(&RowRange::Table(Table::Refused))
                .await?
                .into_iter()
                .filter_map(|row| match row {
                    Row::Refused(row) => Some(HeldRecord {
                        key: row.key,
                        reason: HeldRecordReason::Refused { code: row.code },
                    }),
                    _ => None,
                }),
        );
        held.retain(|record| self.shows(&record.key));
        Ok(held)
    }
}
