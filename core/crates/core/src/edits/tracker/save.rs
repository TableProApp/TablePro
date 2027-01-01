use std::collections::{HashMap, VecDeque};

use super::super::column_relayout::{ColumnRelayout, Misfit};
use super::super::outcome::{PendingState, SaveOutcome, SaveSnapshot, TrackerRejection, UnknownCause};
use super::super::save_batch::{SaveBatch, SaveTarget};
use super::super::touch::Touch;
use super::super::tracker_delta::TrackerDelta;
use super::super::undo_memory::Steps;
use super::super::undo_op::HeldStep;
use super::row_key::{KeyValue, RowKey};
use super::{DraftRow, InFlightSave, SetAside, StatementSource, TabChangeTracker, dedup};
use crate::dml::BuildSqlError;
use crate::edit::CellInput;
use crate::meta::RowIdentity;
use crate::save::{ChangeSet, RowChange, RowUpdate};
use crate::{ColumnInfo, Value};

impl TabChangeTracker {
    /// What the user changed, as the change set a save is planned from.
    ///
    /// One change per row, ordered by when the row was last touched, so
    /// the statements run in the order the user made the edits: a row
    /// deleted and then replaced by a draft with the same unique value
    /// saves, because its DELETE runs first. Rows are named by their
    /// primary key in column order, which is the identity `pk_identity`
    /// describes, so the keys bind straight back. A draft cell the user
    /// left empty asks for the server's default where the column has
    /// one, as does any column the server fills.
    pub fn change_set(&self, columns: &[ColumnInfo]) -> Result<TrackedChanges, BuildSqlError> {
        let mut rows: Vec<(Touch, RowChange, StatementSource)> = Vec::new();
        for draft in self.drafts.values() {
            rows.push((
                draft.touched,
                RowChange::Insert {
                    cells: insert_cells(columns, draft),
                },
                StatementSource::Insert {
                    draft_id: draft.draft_id,
                },
            ));
        }

        // One UPDATE per row, setting only the cells that moved, so a
        // concurrent edit to a column this user never touched survives.
        let mut per_row = HashMap::new();
        for ((row_key, col), edit) in &self.updates {
            if self.deletes.contains_key(row_key) {
                continue;
            }
            per_row.entry(row_key).or_insert_with(Vec::new).push((*col, edit));
        }
        for (row_key, mut cells) in per_row {
            let RowKey::Persisted(key) = row_key else {
                continue;
            };
            require_key(columns)?;
            cells.sort_by_key(|(col, _)| *col);
            let touched = cells.iter().map(|(_, edit)| edit.touched).max().unwrap_or_default();
            let read = cells
                .iter()
                .filter_map(|(col, edit)| edit.original.clone().map(|value| (*col, value)))
                .collect();
            rows.push((
                touched,
                RowChange::Update(RowUpdate {
                    key: key_values(key),
                    assignments: cells
                        .into_iter()
                        .map(|(col, edit)| (col, edit.pending.clone()))
                        .collect(),
                    read,
                }),
                StatementSource::Update {
                    row_key: row_key.clone(),
                },
            ));
        }

        for (row_key, mark) in &self.deletes {
            let RowKey::Persisted(key) = row_key else {
                continue;
            };
            require_key(columns)?;
            rows.push((
                mark.touched,
                RowChange::Delete { key: key_values(key) },
                StatementSource::Delete {
                    row_key: row_key.clone(),
                },
            ));
        }

        // Every edit takes its own touch, so no two rows share one and
        // the order does not depend on how the maps iterated.
        rows.sort_by_key(|(touched, ..)| *touched);
        let (changes, sources) = rows.into_iter().map(|(_, change, source)| (change, source)).unzip();
        Ok(TrackedChanges {
            changes: ChangeSet { changes },
            sources,
        })
    }

    /// Columns read again move every pending change to the column of
    /// the same name. A change they have no place for is set aside.
    pub fn set_target(&mut self, target: SaveTarget) -> TrackerDelta {
        let columns = target.columns.clone();
        match self.target.replace(target) {
            Some(previous) if previous.columns != columns => {
                self.relayout(&ColumnRelayout::new(&previous.columns, &columns))
            }
            _ => self.delta(Vec::new()),
        }
    }

    fn relayout(&mut self, layout: &ColumnRelayout<'_>) -> TrackerDelta {
        let mut rows = Vec::new();
        let mut removed_drafts = Vec::new();
        let set_aside = self.set_aside.len();
        for ((row_key, col), edit) in std::mem::take(&mut self.updates) {
            match layout
                .key(&row_key)
                .and_then(|()| layout.input_cell(col, &edit.pending))
            {
                Ok(moved) => {
                    self.updates.insert((row_key.clone(), moved), edit);
                }
                Err(misfit) => self.set_aside.push(SetAside {
                    touched: edit.touched,
                    misfit,
                }),
            }
            rows.push(row_key);
        }
        for (row_key, mut mark) in std::mem::take(&mut self.deletes) {
            match layout.key(&row_key) {
                Ok(()) => {
                    mark.original_values = layout.fetched(&mark.original_values);
                    self.deletes.insert(row_key.clone(), mark);
                }
                Err(misfit) => self.set_aside.push(SetAside {
                    touched: mark.touched,
                    misfit,
                }),
            }
            rows.push(row_key);
        }
        for (draft_id, mut draft) in std::mem::take(&mut self.drafts) {
            match layout.draft(&draft.cells) {
                Ok(cells) => {
                    draft.cells = cells;
                    self.drafts.insert(draft_id, draft);
                }
                Err(misfit) => {
                    removed_drafts.push(draft.draft_id);
                    self.set_aside.push(SetAside {
                        touched: draft.touched,
                        misfit,
                    });
                }
            }
        }
        if let Some(save) = self.saving.as_mut() {
            save.written = std::mem::take(&mut save.written)
                .into_iter()
                .filter_map(|((row_key, col), value)| {
                    layout.key(&row_key).ok()?;
                    Some(((row_key, layout.position(col)?), value))
                })
                .collect();
        }
        let moved = |steps: &VecDeque<HeldStep>| -> Option<VecDeque<HeldStep>> {
            steps
                .iter()
                .map(|step| Some(HeldStep::new(step.op.relayout(layout)?, step.age)))
                .collect()
        };
        {
            let mut steps = self.history.steps();
            *steps = match (
                self.set_aside.len() == set_aside,
                moved(&steps.undo),
                moved(&steps.redo),
            ) {
                (true, Some(undo), Some(redo)) => Steps { undo, redo },
                // A step back would bring a change to a place it no longer has.
                _ => Steps::default(),
            };
        }
        dedup(&mut rows);
        TrackerDelta {
            removed_drafts,
            ..self.delta(rows)
        }
    }

    /// Why the changes set aside cannot be saved, the key first since
    /// it strands every edited row.
    fn set_aside_rejection(&self) -> Option<TrackerRejection> {
        if self.set_aside.is_empty() {
            return None;
        }
        if self.set_aside.iter().any(|change| change.misfit == Misfit::Key) {
            return Some(TrackerRejection::KeyChanged);
        }
        let mut columns: Vec<String> = Vec::new();
        for change in &self.set_aside {
            if let Misfit::Columns(names) = &change.misfit {
                for name in names {
                    if !columns.contains(name) {
                        columns.push(name.clone());
                    }
                }
            }
        }
        Some(TrackerRejection::ColumnsChanged(columns))
    }

    pub fn pending_state(&self) -> PendingState {
        if let Some(cause) = &self.outcome_unknown {
            return PendingState::OutcomeUnknown(cause.clone());
        }
        if self.saving.is_some() {
            return PendingState::Saving;
        }
        match self.pending_count() {
            0 => PendingState::Clean,
            _ => PendingState::Unsaved,
        }
    }

    /// What Save would write now, leaving it all in place. `None` when
    /// there is nothing to save.
    pub fn preview_save(&self) -> Result<Option<(SaveTarget, TrackedChanges)>, TrackerRejection> {
        if self.outcome_unknown.is_some() {
            return Err(TrackerRejection::OutcomeUnknown);
        }
        if self.saving.is_some() {
            return Err(TrackerRejection::AlreadySaving);
        }
        if let Some(rejection) = self.set_aside_rejection() {
            return Err(rejection);
        }
        if self.pending_count() == 0 {
            return Ok(None);
        }
        let Some(target) = self.target.clone() else {
            return Err(TrackerRejection::ColumnsNotRead);
        };
        let changes = self.change_set(&target.columns).map_err(TrackerRejection::Build)?;
        Ok((!changes.changes.is_empty()).then_some((target, changes)))
    }

    /// Take what Save writes, and hold it as in flight until it settles.
    /// `None` when there is nothing to save.
    pub fn begin_save(&mut self) -> Result<Option<SaveBatch>, TrackerRejection> {
        let Some((target, changes)) = self.preview_save()? else {
            return Ok(None);
        };
        let snapshot = SaveSnapshot(self.next_touch);
        self.error_row = None;
        let written = self
            .updates
            .iter()
            .filter(|((row_key, _), _)| matches!(row_key, RowKey::Persisted(_)) && !self.deletes.contains_key(row_key))
            .map(|(cell, edit)| (cell.clone(), edit.pending.clone()))
            .collect();
        self.saving = Some(InFlightSave { snapshot, written });
        Ok(Some(SaveBatch {
            table: target.table,
            columns: target.columns,
            changes,
            snapshot,
        }))
    }

    /// End the save `snapshot` began. A commit drops what it wrote and
    /// keeps every edit made while it ran, now measured against what the
    /// save wrote; a rollback keeps everything, measured against what was
    /// fetched; an unknown outcome keeps everything and refuses the next
    /// save.
    pub fn settle_save(&mut self, outcome: &SaveOutcome, snapshot: SaveSnapshot) -> TrackerDelta {
        let written = self
            .saving
            .take_if(|save| save.snapshot == snapshot)
            .map(|save| save.written)
            .unwrap_or_default();
        match outcome {
            SaveOutcome::Committed { .. } => {
                let mut delta = self.drop_saved(snapshot);
                delta.changed.extend(self.rebase(written, true));
                dedup(&mut delta.changed);
                delta.pending_count = self.pending_count();
                delta
            }
            SaveOutcome::RolledBack => {
                let rows = self.rebase(written, false);
                self.delta(rows)
            }
            SaveOutcome::Unknown(cause) => {
                self.mark_outcome_unknown(cause.clone());
                self.delta(Vec::new())
            }
        }
    }

    pub fn mark_outcome_unknown(&mut self, cause: UnknownCause) {
        self.outcome_unknown = Some(cause);
    }

    /// Edits made to cells a settled save wrote. After a commit the cell
    /// holds what the save wrote, which becomes the value an edit is
    /// measured against; after a rollback it still holds what was
    /// fetched. Either way an edit back to that value is no change.
    fn rebase(&mut self, written: HashMap<(RowKey, usize), CellInput>, committed: bool) -> Vec<RowKey> {
        let mut rows = Vec::new();
        for (cell, input) in written {
            let Some(edit) = self.updates.get_mut(&cell) else {
                continue;
            };
            if committed {
                // What the server computed is not known here, so no
                // later edit is a return to it.
                edit.original = input.value().cloned();
            }
            if edit.is_no_change() {
                self.updates.remove(&cell);
                rows.push(cell.0);
            }
        }
        dedup(&mut rows);
        rows
    }

    fn drop_saved(&mut self, snapshot: SaveSnapshot) -> TrackerDelta {
        let mut rows = Vec::new();
        let mut removed_drafts = Vec::new();
        self.updates.retain(|(row_key, _), edit| {
            let saved = snapshot.includes(edit.touched);
            if saved {
                rows.push(row_key.clone());
            }
            !saved
        });
        self.deletes.retain(|row_key, mark| {
            let saved = snapshot.includes(mark.touched);
            if saved {
                rows.push(row_key.clone());
            }
            !saved
        });
        self.set_aside.retain(|change| !snapshot.includes(change.touched));
        self.drafts.retain(|_, draft| {
            let saved = snapshot.includes(draft.touched);
            if saved {
                rows.push(RowKey::Draft(draft.draft_id));
                removed_drafts.push(draft.draft_id);
            }
            !saved
        });
        // The history describes edits against rows as they were read,
        // and the saved ones are now the rows themselves.
        self.history.clear();
        dedup(&mut rows);
        TrackerDelta {
            removed_drafts,
            ..self.delta(rows)
        }
    }
}

/// The tracker's changes in the form a save plans from, with the row
/// each one came from.
#[derive(Debug, Clone, Default)]
pub struct TrackedChanges {
    pub changes: ChangeSet,
    sources: Vec<StatementSource>,
}

impl TrackedChanges {
    /// The grid row behind one change, by its position in `changes`.
    pub fn source(&self, change: usize) -> Option<StatementSource> {
        self.sources.get(change).cloned()
    }
}

/// The identity the tracker's row keys are written in: the primary key
/// columns, in the order the table lists them.
pub fn pk_identity(columns: &[ColumnInfo]) -> RowIdentity {
    RowIdentity::UniqueKey {
        columns: columns
            .iter()
            .filter(|column| column.primary_key)
            .map(|column| column.name.clone())
            .collect(),
    }
}

fn require_key(columns: &[ColumnInfo]) -> Result<(), BuildSqlError> {
    match columns.iter().any(|column| column.primary_key) {
        true => Ok(()),
        false => Err(BuildSqlError::NoRowIdentity),
    }
}

fn key_values(key: &[KeyValue]) -> Vec<Value> {
    key.iter().map(|part| part.value().clone()).collect()
}

/// A column the server always fills is left to it whatever the draft
/// holds: SQL Server IDENTITY and PostgreSQL GENERATED ALWAYS refuse a
/// value.
pub(super) fn insert_cells(columns: &[ColumnInfo], draft: &DraftRow) -> Vec<CellInput> {
    columns
        .iter()
        .zip(&draft.cells)
        .map(
            |(column, input)| match column.is_auto_increment || column.is_generated {
                true => CellInput::Default,
                false => input.clone(),
            },
        )
        .collect()
}
