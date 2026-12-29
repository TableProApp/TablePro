// What a move writes beside the items (0157): its rows, and what a publish of everything may no longer take for this
// device's own. It lands in the same save as the items it is about.

use tablepro_records::record_id::library_ids_match;
use tablepro_storage::{TeamLibraryKind, TeamLibraryLedger, TeamLibraryMove, TeamLibraryRef, TeamLibraryStore};

use super::super::ServiceSync;
use crate::api::error::SyncError;

#[derive(Debug, Default)]
pub(super) struct Ledger {
    pub(super) began: Vec<TeamLibraryMove>,
    pub(super) over: Vec<TeamLibraryMove>,
    // Over with the source kept, and why, for the person to read.
    pub(super) ended: Vec<(TeamLibraryMove, String)>,
    // A row as it was, and as it is now.
    pub(super) changed: Vec<(TeamLibraryMove, TeamLibraryMove)>,
}

impl Ledger {
    pub(super) fn over(row: &TeamLibraryMove) -> Self {
        Self {
            over: vec![row.clone()],
            ..Self::default()
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.began.is_empty() && self.over.is_empty() && self.ended.is_empty() && self.changed.is_empty()
    }

    pub(super) fn write(self, ledger: &mut TeamLibraryLedger<'_>) {
        ledger.moves.retain(|held| !self.over.contains(held));
        let ended = self.ended.into_iter().map(|(row, code)| {
            let now = TeamLibraryMove {
                ended: Some(code),
                ..row.clone()
            };
            (row, now)
        });
        for (row, now) in self.changed.into_iter().chain(ended) {
            if let Some(held) = ledger.moves.iter_mut().find(|held| **held == row) {
                *held = now;
            }
        }
        for row in self.began {
            ledger.moves.retain(|held| !held.names(row.kind, &row.id));
            // Once My Queries no longer holds it, a publish to any team would take its copy for one this device removed.
            for local in ledger.locals.iter_mut() {
                local.published.retain(|held| !row.names(held.kind, &held.id));
                local.claims.retain(|held| !row.names(held.kind, &held.id));
            }
            if let Some(team) = &row.to {
                let local = ledger.local(team);
                local.declined.retain(|held| !row.names(held.kind, &held.id));
                if !local.moved_in.iter().any(|held| held.names(row.kind, &row.id)) {
                    local.moved_in.push(TeamLibraryRef {
                        kind: row.kind,
                        id: row.id.clone(),
                    });
                }
            }
            ledger.moves.push(row);
        }
    }
}

impl ServiceSync {
    // Also the moves that are over and that the person has not read about.
    pub(super) async fn move_rows(&self) -> Result<Vec<TeamLibraryMove>, SyncError> {
        self.store_read(TeamLibraryStore::moves_blocking).await
    }

    pub(super) async fn live_rows(&self) -> Result<Vec<TeamLibraryMove>, SyncError> {
        let mut rows = self.move_rows().await?;
        rows.retain(|row| row.ended.is_none());
        Ok(rows)
    }

    pub(super) async fn update_ledger(&self, change: Ledger) -> Result<(), SyncError> {
        if change.is_empty() {
            return Ok(());
        }
        self.check_stop()?;
        self.store_write(move |store| store.update_ledger_blocking(|ledger| change.write(ledger)))
            .await
    }

    // The person turned down or discarded what these moves put in the team, so each source stays and nothing is asked.
    pub(super) async fn forget_moves_into(
        &self,
        team: &str,
        items: &[(TeamLibraryKind, String)],
    ) -> Result<(), SyncError> {
        let mut over = self.live_rows().await?;
        over.retain(|row| {
            row.to.as_deref() == Some(team)
                && items
                    .iter()
                    .any(|(kind, id)| row.kind == *kind && library_ids_match(&row.id, id))
        });
        self.update_ledger(Ledger {
            over,
            ..Ledger::default()
        })
        .await
    }
}
