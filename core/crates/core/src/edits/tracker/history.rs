use std::collections::HashSet;

use super::super::touch::Touch;
use super::super::tracker_delta::TrackerDelta;
use super::super::undo_op::{DeleteStep, UndoOp};
use super::row_key::{CellKey, RowKey};
use super::{CellEdit, DeleteMark, DraftRow, TabChangeTracker, dedup};
use crate::edit::CellInput;

pub(super) const UNDO_LIMIT: usize = 50;

impl TabChangeTracker {
    pub(super) fn push_undo(&mut self, op: UndoOp) {
        if self.undo.len() == UNDO_LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(op);
        self.redo.clear();
    }

    pub(super) fn put_cell_edit(&mut self, row_key: &RowKey, col: usize, edit: Option<CellEdit>) -> TrackerDelta {
        // An edit equal to the fetched value is kept only while a save
        // writes the cell. Undo and redo wait for the save, so they find
        // such an edit no longer changing anything.
        let edit = edit.filter(|edit| !edit.is_no_change() || self.is_being_written(row_key, col));
        match edit {
            Some(edit) => self.updates.insert((row_key.clone(), col), edit),
            None => self.updates.remove(&(row_key, col) as &dyn CellKey),
        };
        self.delta(vec![row_key.clone()])
    }

    /// Undo puts each step's `before` back, last step first; redo puts
    /// each `after` back in order.
    fn put_delete_marks(&mut self, steps: &[DeleteStep], undo: bool) -> TrackerDelta {
        let mut put = |row_key: &RowKey, mark: Option<DeleteMark>| match mark {
            Some(mark) => self.deletes.insert(row_key.clone(), mark),
            None => self.deletes.remove(row_key),
        };
        if undo {
            for step in steps.iter().rev() {
                put(&step.row_key, step.before.clone());
            }
        } else {
            for step in steps {
                put(&step.row_key, step.after.clone());
            }
        }
        self.delta(steps.iter().map(|step| step.row_key.clone()).collect())
    }

    pub(super) fn put_drafts(&mut self, drafts: Vec<DraftRow>) -> TrackerDelta {
        let draft_ids: Vec<u64> = drafts.iter().map(|draft| draft.draft_id).collect();
        self.drafts
            .extend(drafts.into_iter().map(|draft| (draft.draft_id, draft)));
        TrackerDelta {
            inserted_drafts: draft_ids.clone(),
            ..self.delta(draft_ids.into_iter().map(RowKey::Draft).collect())
        }
    }

    fn remove_drafts(&mut self, drafts: &[DraftRow]) -> TrackerDelta {
        let draft_ids: Vec<u64> = drafts.iter().map(|draft| draft.draft_id).collect();
        let removed: HashSet<u64> = draft_ids.iter().copied().collect();
        self.drafts.retain(|draft_id, _| !removed.contains(draft_id));
        TrackerDelta {
            removed_drafts: draft_ids.clone(),
            ..self.delta(draft_ids.into_iter().map(RowKey::Draft).collect())
        }
    }

    pub(super) fn put_draft_cell(
        &mut self,
        draft_id: u64,
        col: usize,
        input: CellInput,
        touched: Touch,
    ) -> TrackerDelta {
        let Some(draft) = self.drafts.get_mut(&draft_id) else {
            return self.delta(Vec::new());
        };
        let Some(cell) = draft.cells.get_mut(col) else {
            return self.delta(Vec::new());
        };
        *cell = input;
        draft.touched = touched;
        self.delta(vec![RowKey::Draft(draft_id)])
    }

    /// Nothing while a save runs: stepping back through edits the save
    /// already sent would show a state the database is not left in.
    pub fn undo(&mut self) -> Option<TrackerDelta> {
        if self.saving.is_some() {
            return None;
        }
        let op = self.undo.pop_back()?;
        let delta = self.undo_op(&op);
        self.unmark_changed_error_row(&delta);
        self.redo.push_back(op);
        Some(delta)
    }

    fn undo_op(&mut self, op: &UndoOp) -> TrackerDelta {
        match op {
            UndoOp::Group { steps } => {
                let mut changed = TrackerDelta::default();
                for step in steps.iter().rev() {
                    let next = self.undo_op(step);
                    changed.changed.extend(next.changed);
                    changed.inserted_drafts.extend(next.inserted_drafts);
                    changed.removed_drafts.extend(next.removed_drafts);
                }
                changed.pending_count = self.pending_count();
                dedup(&mut changed.changed);
                changed
            }
            UndoOp::CellEdit {
                row_key, col, before, ..
            } => self.put_cell_edit(row_key, *col, before.clone()),
            UndoOp::DraftCell {
                draft_id,
                col,
                before,
                before_touch,
                ..
            } => self.put_draft_cell(*draft_id, *col, before.clone(), *before_touch),
            UndoOp::Insert { drafts } => self.remove_drafts(drafts),
            UndoOp::Delete { steps } => self.put_delete_marks(steps, true),
        }
    }

    pub fn redo(&mut self) -> Option<TrackerDelta> {
        if self.saving.is_some() {
            return None;
        }
        let op = self.redo.pop_back()?;
        let delta = self.redo_op(&op);
        self.unmark_changed_error_row(&delta);
        self.undo.push_back(op);
        Some(delta)
    }

    fn redo_op(&mut self, op: &UndoOp) -> TrackerDelta {
        match op {
            UndoOp::Group { steps } => {
                let mut changed = TrackerDelta::default();
                for step in steps {
                    let next = self.redo_op(step);
                    changed.changed.extend(next.changed);
                    changed.inserted_drafts.extend(next.inserted_drafts);
                    changed.removed_drafts.extend(next.removed_drafts);
                }
                changed.pending_count = self.pending_count();
                dedup(&mut changed.changed);
                changed
            }
            UndoOp::CellEdit {
                row_key, col, after, ..
            } => self.put_cell_edit(row_key, *col, after.clone()),
            UndoOp::DraftCell {
                draft_id,
                col,
                after,
                after_touch,
                ..
            } => self.put_draft_cell(*draft_id, *col, after.clone(), *after_touch),
            UndoOp::Insert { drafts } => self.put_drafts(drafts.clone()),
            UndoOp::Delete { steps } => self.put_delete_marks(steps, false),
        }
    }
}
