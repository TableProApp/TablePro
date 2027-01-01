// What a move writes beside the items (0157): its rows, and what a publish of everything may no longer take for this
// device's own. It lands in the same save as the items it is about.

use tablepro_records::record_id::library_ids_match;
use tablepro_storage::{
    TeamLibraryDeparted, TeamLibraryKind, TeamLibraryLedger, TeamLibraryMove, TeamLibraryRef, TeamLibraryRestored,
    TeamLibraryStore,
};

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
    // The copies this save deletes, or the one about to be deleted from My Queries, which is another file.
    pub(super) departed: Vec<TeamLibraryDeparted>,
    // Departures with nothing left to watch.
    pub(super) settled: Vec<TeamLibraryDeparted>,
    // What came back, as the notice of it.
    pub(super) back: Vec<TeamLibraryMove>,
    // What a restore says of values in review. `write_planned` writes them, beside the questions.
    pub(super) restored: Vec<TeamLibraryRestored>,
}

fn put_there_by_a_move(ledger: &mut TeamLibraryLedger<'_>, team: &str, kind: TeamLibraryKind, id: &str) {
    let local = ledger.local(team);
    if !local.moved_in.iter().any(|held| held.names(kind, id)) {
        local.moved_in.push(TeamLibraryRef {
            kind,
            id: id.to_owned(),
        });
    }
}

// The item left the place earlier departures count on, so they count on where it went. One that is back where it left
// from has nothing to watch.
fn depart(departed: &mut Vec<TeamLibraryDeparted>, gone: TeamLibraryDeparted) {
    departed.retain(|held| !(held.names(gone.kind, &gone.id) && held.from == gone.from));
    for held in departed.iter_mut().filter(|held| held.names(gone.kind, &gone.id)) {
        if held.relies_on == gone.from {
            held.relies_on.clone_from(&gone.relies_on);
        }
    }
    departed.retain(|held| held.relies_on != held.from);
    departed.push(gone);
}

impl Ledger {
    pub(super) fn over(row: &TeamLibraryMove) -> Self {
        Self {
            over: vec![row.clone()],
            ..Self::default()
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.began.is_empty()
            && self.over.is_empty()
            && self.ended.is_empty()
            && self.changed.is_empty()
            && self.departed.is_empty()
            && self.settled.is_empty()
            && self.back.is_empty()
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
                put_there_by_a_move(ledger, team, row.kind, &row.id);
            }
            ledger.moves.push(row);
        }
        ledger.departed.retain(|held| !self.settled.contains(held));
        for gone in self.departed {
            depart(ledger.departed, gone);
        }
        for notice in self.back {
            ledger
                .moves
                .retain(|held| held.ended.is_none() || !held.names(notice.kind, &notice.id));
            if let Some(team) = &notice.from {
                put_there_by_a_move(ledger, team, notice.kind, &notice.id);
            }
            ledger.moves.push(notice);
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
