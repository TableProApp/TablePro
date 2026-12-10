//! Pending row edits for one browse tab. Rows are keyed by primary key
//! so an edit survives sort, filter and paging. Every platform reaches
//! it the same way: Linux directly, Windows and macOS through the FFI.

use std::borrow::Borrow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use indexmap::IndexMap;
use indexmap::map::Slice;

use crate::dml::BuildSqlError;
use crate::edit::CellInput;
use crate::meta::RowIdentity;
use crate::save::{ChangeSet, RowChange, RowUpdate};
use crate::ui_model::ChangeSummary;
use crate::value::same_value;
use crate::{ColumnInfo, Value};

use super::cell_overlay::{CellMarks, CellOverlay};
use super::column_relayout::{ColumnRelayout, Misfit};
use super::outcome::{PendingState, SaveOutcome, SaveSnapshot, TrackerRejection, UnknownCause};
use super::save_batch::{SaveBatch, SaveTarget};
use super::touch::Touch;
use super::tracker_delta::TrackerDelta;
use super::tracker_edit::TrackerEdit;
use super::undo_op::{DeleteStep, UndoOp};

const UNDO_LIMIT: usize = 50;

/// Stable identity for a row across sort / filter / page navigation.
/// Persisted rows are keyed by their primary key tuple; draft rows
/// (not yet committed) are keyed by a monotonic local id assigned by
/// the tracker.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RowKey {
    Persisted(Vec<KeyValue>),
    Draft(u64),
}

impl RowKey {
    /// Build a `Persisted` key from an existing row's PK column
    /// values, or `None` if the slice is empty (table has no PK,
    /// editing is blocked at the UI level).
    pub fn from_pk_values(pk_values: &[Value]) -> Option<Self> {
        if pk_values.is_empty() {
            return None;
        }
        Some(RowKey::Persisted(
            pk_values.iter().cloned().map(KeyValue::new).collect(),
        ))
    }
}

/// A cell as the tracker's maps file it, `(RowKey, column)`. A draw looks
/// cells up by a borrowed row key, which finds the same entry without
/// copying the key.
trait CellKey {
    fn row_key(&self) -> &RowKey;
    fn col(&self) -> usize;
}

impl CellKey for (RowKey, usize) {
    fn row_key(&self) -> &RowKey {
        &self.0
    }

    fn col(&self) -> usize {
        self.1
    }
}

impl CellKey for (&RowKey, usize) {
    fn row_key(&self) -> &RowKey {
        self.0
    }

    fn col(&self) -> usize {
        self.1
    }
}

impl<'a> Borrow<dyn CellKey + 'a> for (RowKey, usize) {
    fn borrow(&self) -> &(dyn CellKey + 'a) {
        self
    }
}

// Field by field, as the tuple hashes, so both forms find one entry.
impl<'a> Hash for dyn CellKey + 'a {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.row_key().hash(state);
        self.col().hash(state);
    }
}

impl<'a> PartialEq for dyn CellKey + 'a {
    fn eq(&self, other: &Self) -> bool {
        self.row_key() == other.row_key() && self.col() == other.col()
    }
}

impl<'a> Eq for dyn CellKey + 'a {}

/// A key value that hashes and compares.
///
/// `ValueIdentity` wraps the value itself rather than a mirror of it:
/// a float compares by its bits, so NaN is its own key, and a
/// timestamp compares with its offset. Nothing is flattened to text on
/// the way in, so the value that goes back into the WHERE clause is
/// the one the row was read with.
pub type KeyValue = crate::value::ValueIdentity;

/// A draft row collected by the tracker, one cell per column. A cell
/// left to the server is `CellInput::Default`, which is not a NULL.
#[derive(Debug, Clone, PartialEq)]
pub struct DraftRow {
    pub draft_id: u64,
    pub cells: Vec<CellInput>,
    /// The insert or the latest edit to one of its cells.
    pub touched: Touch,
}

/// A pending edit to a fetched cell.
#[derive(Debug, Clone, PartialEq)]
pub struct CellEdit {
    /// The fetched value. An edit back to it drops the entry. `None`
    /// once a save had the server compute the cell, until it is read again.
    pub original: Option<Value>,
    pub pending: CellInput,
    pub touched: Touch,
}

impl CellEdit {
    /// Whether the edit leaves the cell as it was before it.
    fn is_no_change(&self) -> bool {
        matches!(
            (&self.pending, &self.original),
            (CellInput::Value(pending), Some(original)) if same_value(pending, original)
        )
    }
}

/// A fetched row marked for delete, with the row as it was read.
#[derive(Debug, Clone, PartialEq)]
pub struct DeleteMark {
    pub original_values: Vec<Value>,
    pub touched: Touch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellState {
    Clean,
    Modified,
    InsertDraft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    Clean,
    Modified,
    PendingDelete,
    InsertDraft,
}

/// Which grid row a change came from, so a save that fails at one
/// statement can scroll to and mark the row the user edited.
#[derive(Debug, Clone)]
pub enum StatementSource {
    Insert { draft_id: u64 },
    Update { row_key: RowKey },
    Delete { row_key: RowKey },
}

/// The save that is running: where its edits end, and the value it
/// writes to each cell.
#[derive(Debug)]
struct InFlightSave {
    snapshot: SaveSnapshot,
    /// Until the save settles, each of these cells holds either this
    /// value or the one that was fetched, so no later edit to it can be
    /// called a return to the cell's value.
    written: HashMap<(RowKey, usize), CellInput>,
}

/// A pending change the table's columns no longer have a place for.
/// Saved by its old position it would write another column or row, and
/// dropped it would be lost unseen, so it stays pending and refuses
/// every save until it is discarded.
#[derive(Debug, Clone, PartialEq)]
struct SetAside {
    touched: Touch,
    misfit: Misfit,
}

#[derive(Debug, Default)]
pub struct TabChangeTracker {
    drafts: IndexMap<u64, DraftRow>,
    deletes: HashMap<RowKey, DeleteMark>,
    updates: HashMap<(RowKey, usize), CellEdit>,
    undo: VecDeque<UndoOp>,
    redo: VecDeque<UndoOp>,
    next_draft_id: u64,
    next_touch: Touch,
    /// Row behind the statement the last save failed on, until it is
    /// changed or saved again.
    error_row: Option<RowKey>,
    /// The table and columns the tab last read, which a save is planned
    /// against. Every column position the tracker holds is one in these.
    target: Option<SaveTarget>,
    set_aside: Vec<SetAside>,
    saving: Option<InFlightSave>,
    /// A save that may have landed. Saving again could apply it twice,
    /// so nothing saves until the tab is reloaded or discarded.
    outcome_unknown: Option<UnknownCause>,
    /// Moves on every change the handle makes, so what a draw worked out
    /// from the tracker can tell it is out of date.
    version: u64,
}

impl TabChangeTracker {
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn note_change(&mut self) {
        self.version = self.version.wrapping_add(1);
    }

    pub fn pending_count(&self) -> usize {
        self.drafts.len() + self.deletes.len() + self.updates.len() + self.set_aside.len()
    }

    // By row, as a save writes them: a row with edits that is also deleted counts once, as a delete.
    pub fn change_summary(&self) -> ChangeSummary {
        let updated: HashSet<&RowKey> = self
            .updates
            .keys()
            .map(|(row_key, _)| row_key)
            .filter(|row_key| !self.deletes.contains_key(*row_key))
            .collect();
        let count = |rows: usize| u64::try_from(rows).unwrap_or(u64::MAX);
        ChangeSummary {
            inserted: count(self.drafts.len()),
            updated: count(updated.len()),
            deleted: count(self.deletes.len()),
        }
    }

    pub fn apply(&mut self, edit: TrackerEdit) -> TrackerDelta {
        self.apply_all(vec![edit])
    }

    pub fn apply_all(&mut self, edits: Vec<TrackerEdit>) -> TrackerDelta {
        let mut steps = Vec::new();
        let mut delta = TrackerDelta::default();
        for edit in edits {
            let next = match edit {
                TrackerEdit::DeleteRows { persisted, drafts } => self.delete_rows(persisted, drafts, &mut steps),
                edit if self.edit_is_in_flight(&edit) => self.delta(edit.row_keys()),
                TrackerEdit::Cell {
                    row_key,
                    col,
                    original,
                    value,
                } => self.track_cell_edit(row_key, col, original, value, &mut steps),
                TrackerEdit::DraftCell { draft_id, col, input } => {
                    self.track_draft_cell_edit(draft_id, col, input, &mut steps)
                }
                TrackerEdit::InsertDrafts { rows } => self.track_insert(rows, &mut steps),
            };
            delta.changed.extend(next.changed);
            delta.inserted_drafts.extend(next.inserted_drafts);
            delta.removed_drafts.extend(next.removed_drafts);
        }
        if !steps.is_empty() {
            // The history limit counts user commands, not the cells they change.
            self.push_undo(UndoOp::Group { steps });
        }
        delta.inserted_drafts.retain(|id| self.drafts.contains_key(id));
        dedup(&mut delta.changed);
        delta.pending_count = self.pending_count();
        self.unmark_changed_error_row(&delta);
        delta
    }

    /// An edit that would change what the running save already sent.
    /// An insert or a delete cannot be sent twice, so a draft or a
    /// delete in the save stays as it is until the save settles; a cell
    /// edit is a new value, which the next save writes. A Delete is held
    /// back row by row, so this says whether any of its rows is.
    pub fn edit_is_in_flight(&self, edit: &TrackerEdit) -> bool {
        match edit {
            TrackerEdit::DraftCell { draft_id, .. } => self.draft_in_flight(*draft_id),
            TrackerEdit::Cell { row_key, .. } => self.row_in_flight(row_key),
            TrackerEdit::DeleteRows { persisted, drafts } => {
                persisted.iter().any(|(row_key, _)| self.row_in_flight(row_key))
                    || drafts.iter().any(|draft_id| self.draft_in_flight(*draft_id))
            }
            TrackerEdit::InsertDrafts { .. } => false,
        }
    }

    /// Whether the running save writes `col` of `row_key`, or inserts or
    /// deletes the row.
    pub fn cell_is_saving(&self, row_key: &RowKey, col: usize) -> bool {
        self.saving.is_some() && (self.is_being_written(row_key, col) || self.row_in_flight(row_key))
    }

    fn draft_in_flight(&self, draft_id: u64) -> bool {
        self.saving.as_ref().is_some_and(|save| {
            self.drafts
                .get(&draft_id)
                .is_some_and(|draft| save.snapshot.includes(draft.touched))
        })
    }

    fn row_in_flight(&self, row_key: &RowKey) -> bool {
        match row_key {
            RowKey::Draft(draft_id) => self.draft_in_flight(*draft_id),
            RowKey::Persisted(_) => self.saving.as_ref().is_some_and(|save| {
                self.deletes
                    .get(row_key)
                    .is_some_and(|mark| save.snapshot.includes(mark.touched))
            }),
        }
    }

    fn delta(&self, changed: Vec<RowKey>) -> TrackerDelta {
        TrackerDelta {
            changed,
            pending_count: self.pending_count(),
            ..TrackerDelta::default()
        }
    }

    fn touch(&mut self) -> Touch {
        let touch = self.next_touch;
        self.next_touch = touch.next();
        touch
    }

    fn push_undo(&mut self, op: UndoOp) {
        if self.undo.len() == UNDO_LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(op);
        self.redo.clear();
    }

    fn track_cell_edit(
        &mut self,
        row_key: RowKey,
        col: usize,
        original: Value,
        value: CellInput,
        steps: &mut Vec<UndoOp>,
    ) -> TrackerDelta {
        let before = self.updates.get(&(&row_key, col) as &dyn CellKey).cloned();
        let in_flight = self.is_being_written(&row_key, col);
        let original = before.as_ref().map_or(Some(original), |edit| edit.original.clone());
        let edit = CellEdit {
            original,
            pending: value,
            touched: Touch::default(),
        };
        let after = (in_flight || !edit.is_no_change()).then(|| CellEdit {
            touched: self.touch(),
            ..edit
        });
        steps.push(UndoOp::CellEdit {
            row_key: row_key.clone(),
            col,
            before,
            after: after.clone(),
        });
        self.put_cell_edit(&row_key, col, after)
    }

    fn track_insert(&mut self, rows: Vec<Vec<CellInput>>, steps: &mut Vec<UndoOp>) -> TrackerDelta {
        if rows.is_empty() {
            return self.delta(Vec::new());
        }
        let mut drafts: Vec<DraftRow> = rows
            .into_iter()
            .map(|cells| {
                let draft_id = self.next_draft_id;
                self.next_draft_id += 1;
                DraftRow {
                    draft_id,
                    cells,
                    touched: self.touch(),
                }
            })
            .collect();
        // Drafts are kept bottom up, the last one shown on top, so the
        // rows go in last first to read down in their own order. Their
        // touches keep that order for the save.
        drafts.reverse();
        steps.push(UndoOp::Insert { drafts: drafts.clone() });
        self.put_drafts(drafts)
    }

    /// Marks the saved rows and drops the drafts. The marks are one undo
    /// step; a row the running save is deleting already is held back and
    /// only drawn again.
    fn delete_rows(
        &mut self,
        persisted: Vec<(RowKey, Arc<[Value]>)>,
        drafts: Vec<u64>,
        undo: &mut Vec<UndoOp>,
    ) -> TrackerDelta {
        let mut removed = HashSet::new();
        let removed_drafts: Vec<u64> = drafts
            .iter()
            .copied()
            .filter(|draft_id| {
                self.drafts.contains_key(draft_id) && !self.draft_in_flight(*draft_id) && removed.insert(*draft_id)
            })
            .collect();
        self.drop_drafts(&removed, undo);
        let mut changed: Vec<RowKey> = drafts.into_iter().map(RowKey::Draft).collect();
        let mut steps = Vec::new();
        for (row_key, original) in persisted {
            changed.push(row_key.clone());
            if self.row_in_flight(&row_key) {
                continue;
            }
            let after = DeleteMark {
                original_values: original.to_vec(),
                touched: self.touch(),
            };
            let before = self.deletes.insert(row_key.clone(), after.clone());
            steps.push(DeleteStep {
                row_key,
                before,
                after: Some(after),
            });
        }
        if !steps.is_empty() {
            undo.push(UndoOp::Delete { steps });
        }
        dedup(&mut changed);
        TrackerDelta {
            removed_drafts,
            ..self.delta(changed)
        }
    }

    // A draft's undo and redo entries go with it, so Ctrl+Z cannot bring
    // it back half-edited. One pass over each list for the whole set: a
    // Delete can take every row of the largest paste.
    fn drop_drafts(&mut self, removed: &HashSet<u64>, undo: &mut Vec<UndoOp>) {
        if removed.is_empty() {
            return;
        }
        let gone = |row_key: &RowKey| matches!(row_key, RowKey::Draft(draft_id) if removed.contains(draft_id));
        self.drafts.retain(|draft_id, _| !removed.contains(draft_id));
        self.updates.retain(|(row_key, _), _| !gone(row_key));
        self.deletes.retain(|row_key, _| !gone(row_key));
        self.undo.retain_mut(|op| op.forget_drafts(removed));
        self.redo.retain_mut(|op| op.forget_drafts(removed));
        undo.retain_mut(|op| op.forget_drafts(removed));
    }

    fn track_draft_cell_edit(
        &mut self,
        draft_id: u64,
        col: usize,
        input: CellInput,
        steps: &mut Vec<UndoOp>,
    ) -> TrackerDelta {
        let Some((before, before_touch)) = self.draft_cell(draft_id, col) else {
            return self.delta(Vec::new());
        };
        let after_touch = self.touch();
        steps.push(UndoOp::DraftCell {
            draft_id,
            col,
            before,
            after: input.clone(),
            before_touch,
            after_touch,
        });
        self.put_draft_cell(draft_id, col, input, after_touch)
    }

    fn draft_cell(&self, draft_id: u64, col: usize) -> Option<(CellInput, Touch)> {
        let draft = self.drafts.get(&draft_id)?;
        Some((draft.cells.get(col)?.clone(), draft.touched))
    }

    fn is_being_written(&self, row_key: &RowKey, col: usize) -> bool {
        self.saving
            .as_ref()
            .is_some_and(|save| save.written.contains_key(&(row_key, col) as &dyn CellKey))
    }

    fn put_cell_edit(&mut self, row_key: &RowKey, col: usize, edit: Option<CellEdit>) -> TrackerDelta {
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

    fn put_drafts(&mut self, drafts: Vec<DraftRow>) -> TrackerDelta {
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

    fn put_draft_cell(&mut self, draft_id: u64, col: usize, input: CellInput, touched: Touch) -> TrackerDelta {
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

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Drop every pending change and the undo history. A save whose
    /// outcome was unknown is resolved: the tab reads the table again.
    pub fn discard(&mut self) -> TrackerDelta {
        self.outcome_unknown = None;
        let mut seen = HashSet::new();
        let rows: Vec<RowKey> = self
            .updates
            .keys()
            .map(|(row_key, _)| row_key)
            .chain(self.deletes.keys())
            .cloned()
            .chain(self.drafts.keys().map(|draft_id| RowKey::Draft(*draft_id)))
            .filter(|row_key| seen.insert(row_key.clone()))
            .collect();
        let removed_drafts = self.drafts.keys().copied().collect();
        self.drafts.clear();
        self.deletes.clear();
        self.updates.clear();
        self.set_aside.clear();
        self.undo.clear();
        self.redo.clear();
        let delta = TrackerDelta {
            removed_drafts,
            ..self.delta(rows)
        };
        self.unmark_changed_error_row(&delta);
        delta
    }

    /// Un-delete `keys`: drop their delete marks. The restore is one
    /// undo step, so a step back marks them again. A row the running save
    /// is already deleting is left as it is.
    pub fn restore_rows(&mut self, keys: Vec<RowKey>) -> TrackerDelta {
        let mut steps = Vec::new();
        let mut changed = Vec::new();
        for row_key in keys {
            if self.row_in_flight(&row_key) {
                continue;
            }
            if let Some(mark) = self.deletes.remove(&row_key) {
                steps.push(DeleteStep {
                    row_key: row_key.clone(),
                    before: Some(mark),
                    after: None,
                });
                changed.push(row_key);
            }
        }
        if !steps.is_empty() {
            self.push_undo(UndoOp::Delete { steps });
        }
        dedup(&mut changed);
        let delta = self.delta(changed);
        self.unmark_changed_error_row(&delta);
        delta
    }

    pub fn cell_overlay(&self, row_key: &RowKey, col: usize) -> CellOverlay {
        CellOverlay {
            pending: self.pending_input(row_key, col),
            state: self.cell_state(row_key, col),
        }
    }

    pub fn cell_marks(&self, row_key: &RowKey, col: usize) -> CellMarks {
        CellMarks {
            row_deleted: !self.deletes.is_empty() && self.deletes.contains_key(row_key),
            state: self.cell_state(row_key, col),
        }
    }

    fn cell_state(&self, row_key: &RowKey, col: usize) -> CellState {
        if matches!(row_key, RowKey::Draft(_)) {
            return CellState::InsertDraft;
        }
        if !self.updates.is_empty() && self.updates.contains_key(&(row_key, col) as &dyn CellKey) {
            return CellState::Modified;
        }
        CellState::Clean
    }

    /// The cell's pending input, `None` when it shows what was read.
    pub fn pending_input(&self, row_key: &RowKey, col: usize) -> Option<CellInput> {
        match row_key {
            RowKey::Draft(draft_id) => self.draft_input(*draft_id, col),
            RowKey::Persisted(_) if self.updates.is_empty() => None,
            RowKey::Persisted(_) => self
                .updates
                .get(&(row_key, col) as &dyn CellKey)
                .map(|edit| edit.pending.clone()),
        }
    }

    /// A saved row's pending values among its first `width` columns, in
    /// column order. A value the server computes reads as NULL, as a
    /// draft's does.
    pub fn pending_values(&self, row_key: &RowKey, width: usize) -> Vec<(usize, Value)> {
        if self.updates.is_empty() {
            return Vec::new();
        }
        (0..width)
            .filter_map(|col| {
                self.updates
                    .get(&(row_key, col) as &dyn CellKey)
                    .map(|edit| (col, edit.pending.value().cloned().unwrap_or(Value::Null)))
            })
            .collect()
    }

    /// A saved row's pending cell inputs among its first `width`
    /// columns, in column order, keeping Default and an expression apart
    /// from a value (unlike `pending_values`), so a draw can tint each.
    pub fn pending_inputs(&self, row_key: &RowKey, width: usize) -> Vec<(usize, CellInput)> {
        if self.updates.is_empty() {
            return Vec::new();
        }
        (0..width)
            .filter_map(|col| {
                self.updates
                    .get(&(row_key, col) as &dyn CellKey)
                    .map(|edit| (col, edit.pending.clone()))
            })
            .collect()
    }

    /// Coarse row state. PendingDelete wins over Modified.
    pub fn row_state(&self, row_key: &RowKey) -> RowState {
        if matches!(row_key, RowKey::Draft(_)) {
            return RowState::InsertDraft;
        }
        if self.deletes.contains_key(row_key) {
            return RowState::PendingDelete;
        }
        let any_modified = self.updates.keys().any(|(k, _)| k == row_key);
        if any_modified {
            RowState::Modified
        } else {
            RowState::Clean
        }
    }

    pub fn drafts(&self) -> &Slice<u64, DraftRow> {
        self.drafts.as_slice()
    }

    /// Mark the row a failed save points at. The row marked before, if
    /// another, loses its mark, so both draw again.
    pub fn mark_error_row(&mut self, key: RowKey) -> TrackerDelta {
        let replaced = self.error_row.replace(key.clone()).filter(|previous| *previous != key);
        self.delta(std::iter::once(key).chain(replaced).collect())
    }

    pub fn is_error_row(&self, key: &RowKey) -> bool {
        self.error_row.as_ref() == Some(key)
    }

    /// A change to the marked row is the user's answer to the failure,
    /// so the row no longer reads as not saved.
    fn unmark_changed_error_row(&mut self, delta: &TrackerDelta) {
        if self.error_row.as_ref().is_some_and(|row| delta.changed.contains(row)) {
            self.error_row = None;
        }
    }

    /// A draft's values, with a cell left to the server as NULL.
    pub fn draft_values(&self, draft_id: u64) -> Option<Vec<Value>> {
        self.drafts.get(&draft_id).map(|draft| {
            draft
                .cells
                .iter()
                .map(|input| input.value().cloned().unwrap_or(Value::Null))
                .collect()
        })
    }

    pub fn draft_inputs(&self, draft_id: u64) -> Option<Vec<CellInput>> {
        self.drafts.get(&draft_id).map(|draft| draft.cells.clone())
    }

    pub fn draft_input(&self, draft_id: u64, col: usize) -> Option<CellInput> {
        self.drafts
            .get(&draft_id)
            .and_then(|draft| draft.cells.get(col))
            .cloned()
    }

    /// A draft's cells as its INSERT carries them.
    pub fn draft_cells(&self, draft_id: u64, columns: &[ColumnInfo]) -> Option<Vec<CellInput>> {
        self.drafts.get(&draft_id).map(|draft| insert_cells(columns, draft))
    }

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
        let undo: Option<VecDeque<UndoOp>> = self.undo.iter().map(|op| op.relayout(layout)).collect();
        let redo: Option<VecDeque<UndoOp>> = self.redo.iter().map(|op| op.relayout(layout)).collect();
        match (self.set_aside.len() == set_aside, undo, redo) {
            (true, Some(undo), Some(redo)) => {
                self.undo = undo;
                self.redo = redo;
            }
            // A step back would bring a change to a place it no longer has.
            _ => {
                self.undo.clear();
                self.redo.clear();
            }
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
        self.undo.clear();
        self.redo.clear();
        dedup(&mut rows);
        TrackerDelta {
            removed_drafts,
            ..self.delta(rows)
        }
    }
}

fn dedup(rows: &mut Vec<RowKey>) {
    let mut seen = HashSet::new();
    rows.retain(|row_key| seen.insert(row_key.clone()));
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
fn insert_cells(columns: &[ColumnInfo], draft: &DraftRow) -> Vec<CellInput> {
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

#[cfg(test)]
mod tests {
    /// A column carrying the server's spelling and the kind it means,
    /// which is what these tests exercise. The fixture stands in for the
    /// catalogue, which is where this catalog text comes from in production.
    fn test_column(name: &str, type_name: &str) -> crate::ColumnInfo {
        let kind = crate::column::classify_type_name(type_name);
        crate::ColumnInfo {
            name: name.to_owned(),
            column_type: crate::column::ColumnType {
                name: type_name.to_owned(),
                dynamic_storage: crate::column::has_dynamic_storage(&kind),
                kind,
                catalog: Some(crate::column::CatalogType {
                    declaration: crate::column::SqlTypeExpr::from_catalog_text(type_name),
                    cast_target: crate::column::SqlTypeExpr::from_catalog_text(type_name),
                }),
                read_form: crate::column::ReadForm::Native,
            },
            nullable: true,
            primary_key: false,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: crate::column::ColumnDefault::None,
            comment: None,
        }
    }

    use super::*;
    use crate::ColumnInfo;
    use crate::dialect::TestDialect;
    use crate::edit::new_draft_cell;

    fn pk_col(name: &str) -> ColumnInfo {
        ColumnInfo {
            name: name.into(),
            column_type: test_column("", "integer").column_type,
            nullable: false,
            primary_key: true,
            is_auto_increment: true,
            default: crate::column::ColumnDefault::None,
            is_generated: false,
            partition_scoped: false,
            comment: None,
        }
    }

    fn data_col(name: &str) -> ColumnInfo {
        ColumnInfo {
            name: name.into(),
            column_type: test_column("", "text").column_type,
            nullable: false,
            primary_key: false,
            is_auto_increment: false,
            default: crate::column::ColumnDefault::None,
            is_generated: false,
            partition_scoped: false,
            comment: None,
        }
    }

    fn rk(values: &[Value]) -> RowKey {
        RowKey::from_pk_values(values).unwrap()
    }

    fn insert(t: &mut TabChangeTracker, values: Vec<Value>) -> u64 {
        match t
            .apply(TrackerEdit::InsertDrafts {
                rows: vec![values.into_iter().map(CellInput::Value).collect()],
            })
            .inserted_drafts
            .as_slice()
        {
            [draft_id] => *draft_id,
            other => panic!("an insert adds one draft row: {other:?}"),
        }
    }

    fn delete(t: &mut TabChangeTracker, row_key: RowKey, original: Vec<Value>) -> TrackerDelta {
        t.apply(TrackerEdit::DeleteRows {
            persisted: vec![(row_key, original.into())],
            drafts: Vec::new(),
        })
    }

    fn drop_drafts(t: &mut TabChangeTracker, drafts: Vec<u64>) -> TrackerDelta {
        t.apply(TrackerEdit::DeleteRows {
            persisted: Vec::new(),
            drafts,
        })
    }

    #[test]
    fn restore_drops_the_delete_mark_and_undo_marks_again() {
        let mut t = TabChangeTracker::default();
        let key = rk(&[Value::Int(1)]);
        delete(&mut t, key.clone(), vec![Value::Int(1)]);
        assert_eq!(t.row_state(&key), RowState::PendingDelete);
        assert_eq!(t.pending_count(), 1);

        let delta = t.restore_rows(vec![key.clone()]);

        assert_eq!(delta.changed, vec![key.clone()]);
        assert_eq!(t.row_state(&key), RowState::Clean);
        assert_eq!(t.pending_count(), 0);

        t.undo().expect("a restore to undo");
        assert_eq!(t.row_state(&key), RowState::PendingDelete);
        t.redo().expect("a restore to redo");
        assert_eq!(t.row_state(&key), RowState::Clean);
    }

    #[test]
    fn cell_edit_creates_modified_state() {
        let mut t = TabChangeTracker::default();
        let key = rk(&[Value::Int(1)]);
        t.apply(TrackerEdit::Cell {
            row_key: key.clone(),
            col: 1,
            original: Value::Text("a".into()),
            value: CellInput::Value(Value::Text("b".into())),
        });
        assert_eq!(t.cell_state(&key, 1), CellState::Modified);
        assert_eq!(t.row_state(&key), RowState::Modified);
        assert_eq!(t.pending_count(), 1);
    }

    #[test]
    fn cell_edit_back_to_original_drops_modification() {
        let mut t = TabChangeTracker::default();
        let key = rk(&[Value::Int(1)]);
        t.apply(TrackerEdit::Cell {
            row_key: key.clone(),
            col: 1,
            original: Value::Text("a".into()),
            value: CellInput::Value(Value::Text("b".into())),
        });
        // User edits again, this time back to "a"
        t.apply(TrackerEdit::Cell {
            row_key: key.clone(),
            col: 1,
            original: Value::Text("a".into()),
            value: CellInput::Value(Value::Text("a".into())),
        });
        assert_eq!(t.cell_state(&key, 1), CellState::Clean);
        // pending_count drops; undo stack still has 2 ops
        assert_eq!(t.pending_count(), 0);
        assert!(t.can_undo());
    }

    #[test]
    fn the_change_summary_counts_rows_not_cells() {
        let mut t = TabChangeTracker::default();
        let (edited, both) = (rk(&[Value::Int(1)]), rk(&[Value::Int(2)]));
        for (row_key, col) in [(&edited, 1), (&edited, 2), (&both, 1)] {
            t.apply(TrackerEdit::Cell {
                row_key: row_key.clone(),
                col,
                original: Value::Text("a".into()),
                value: CellInput::Value(Value::Text("b".into())),
            });
        }
        delete(&mut t, both, vec![Value::Int(2)]);
        insert(&mut t, vec![Value::Null, Value::Null]);

        assert_eq!(
            t.change_summary(),
            ChangeSummary {
                inserted: 1,
                updated: 1,
                deleted: 1,
            }
        );
        t.discard();
        assert!(t.change_summary().is_empty());
    }

    #[test]
    fn insert_assigns_unique_draft_ids() {
        let mut t = TabChangeTracker::default();
        let k1 = insert(&mut t, vec![Value::Null, Value::Null]);
        let k2 = insert(&mut t, vec![Value::Null, Value::Null]);
        assert_ne!(k1, k2);
        assert_eq!(t.drafts().len(), 2);
        assert_eq!(t.pending_count(), 2);
    }

    #[test]
    fn cell_marks_tint_a_cell_by_its_own_edit_and_its_rows_delete() {
        let mut t = TabChangeTracker::default();
        let (edited, deleted) = (rk(&[Value::Int(1)]), rk(&[Value::Int(2)]));
        t.apply(TrackerEdit::Cell {
            row_key: edited.clone(),
            col: 1,
            original: Value::Text("a".into()),
            value: CellInput::Value(Value::Text("b".into())),
        });
        delete(&mut t, deleted.clone(), vec![Value::Int(2), Value::Text("c".into())]);
        let draft = RowKey::Draft(insert(&mut t, vec![Value::Null, Value::Null]));

        let marks = |key: &RowKey, col| {
            let marks = t.cell_marks(key, col);
            (marks.row_deleted, marks.state)
        };
        assert_eq!(marks(&edited, 1), (false, CellState::Modified));
        assert_eq!(marks(&edited, 0), (false, CellState::Clean));
        assert_eq!(marks(&deleted, 0), (true, CellState::Clean));
        assert_eq!(marks(&draft, 0), (false, CellState::InsertDraft));
    }

    #[test]
    fn a_cell_is_found_by_a_borrowed_key_of_many_parts() {
        let mut t = TabChangeTracker::default();
        let key = rk(&[Value::Int(1), Value::Text("north".into())]);
        t.apply(TrackerEdit::Cell {
            row_key: key.clone(),
            col: 2,
            original: Value::Text("a".into()),
            value: CellInput::Value(Value::Text("b".into())),
        });
        let other = rk(&[Value::Int(1), Value::Text("south".into())]);

        assert_eq!(t.cell_marks(&key, 2).state, CellState::Modified);
        assert_eq!(
            t.pending_input(&key, 2),
            Some(CellInput::Value(Value::Text("b".into())))
        );
        assert_eq!(t.cell_marks(&key, 1).state, CellState::Clean);
        assert_eq!(t.cell_marks(&other, 2).state, CellState::Clean);
        assert_eq!(t.pending_input(&other, 2), None);
        assert_eq!(t.pending_values(&key, 3), vec![(2, Value::Text("b".into()))]);
    }

    #[test]
    fn delete_marks_row_pending() {
        let mut t = TabChangeTracker::default();
        let key = rk(&[Value::Int(7)]);
        delete(&mut t, key.clone(), vec![Value::Int(7), Value::Text("dave".into())]);
        assert_eq!(t.row_state(&key), RowState::PendingDelete);
        assert_eq!(t.pending_count(), 1);
    }

    #[test]
    fn undo_reverts_cell_edit() {
        let mut t = TabChangeTracker::default();
        let key = rk(&[Value::Int(1)]);
        t.apply(TrackerEdit::Cell {
            row_key: key.clone(),
            col: 1,
            original: Value::Text("a".into()),
            value: CellInput::Value(Value::Text("b".into())),
        });
        let undone = t.undo();
        assert_eq!(undone.map(|delta| delta.changed), Some(vec![key.clone()]));
        assert_eq!(t.cell_state(&key, 1), CellState::Clean);
        assert!(t.can_redo());
    }

    #[test]
    fn redo_reapplies_cell_edit() {
        let mut t = TabChangeTracker::default();
        let key = rk(&[Value::Int(1)]);
        t.apply(TrackerEdit::Cell {
            row_key: key.clone(),
            col: 1,
            original: Value::Text("a".into()),
            value: CellInput::Value(Value::Text("b".into())),
        });
        t.undo();
        t.redo();
        assert_eq!(t.cell_state(&key, 1), CellState::Modified);
    }

    #[test]
    fn undo_stack_caps_at_50() {
        let mut t = TabChangeTracker::default();
        let key = rk(&[Value::Int(1)]);
        for i in 0..100 {
            t.apply(TrackerEdit::Cell {
                row_key: key.clone(),
                col: 1,
                original: Value::Int(i),
                value: CellInput::Value(Value::Int(i + 1)),
            });
        }
        assert_eq!(t.undo.len(), UNDO_LIMIT);
    }

    #[test]
    fn clear_removes_all_state() {
        let mut t = TabChangeTracker::default();
        let key = rk(&[Value::Int(1)]);
        t.apply(TrackerEdit::Cell {
            row_key: key.clone(),
            col: 1,
            original: Value::Text("a".into()),
            value: CellInput::Value(Value::Text("b".into())),
        });
        t.apply(TrackerEdit::InsertDrafts {
            rows: vec![vec![CellInput::Value(Value::Null)]],
        });
        delete(&mut t, rk(&[Value::Int(2)]), vec![Value::Int(2)]);
        t.discard();
        assert_eq!(t.pending_count(), 0);
        assert!(!t.can_undo());
    }

    fn plan(tracker: &TabChangeTracker, columns: &[ColumnInfo]) -> (TrackedChanges, crate::save::SavePlan) {
        let tracked = tracker.change_set(columns).unwrap();
        let table = crate::meta::TableRef::unqualified("t");
        let plan = crate::save::plan_save(
            &TestDialect::exact(),
            &table,
            columns,
            &pk_identity(columns),
            &tracked.changes,
        )
        .unwrap();
        (tracked, plan)
    }

    fn text(value: &str) -> Value {
        Value::Text(value.into())
    }

    fn edit(t: &mut TabChangeTracker, id: i64, from: &str, to: &str) {
        t.apply(TrackerEdit::Cell {
            row_key: rk(&[Value::Int(id)]),
            col: 1,
            original: text(from),
            value: CellInput::Value(text(to)),
        });
    }

    /// The cell as the grid draws it, over a fetched "a".
    fn pending(t: &TabChangeTracker, id: i64) -> Value {
        t.cell_overlay(&rk(&[Value::Int(id)]), 1).shown(text("a"))
    }

    /// Each change as a verb and the key or draft it names, which is
    /// what the save order is about.
    fn script(t: &TabChangeTracker, columns: &[ColumnInfo]) -> Vec<String> {
        let tracked = t.change_set(columns).unwrap();
        tracked
            .changes
            .changes
            .iter()
            .enumerate()
            .map(|(index, change)| match (change, tracked.source(index)) {
                (RowChange::Insert { .. }, Some(StatementSource::Insert { draft_id })) => format!("insert {draft_id}"),
                (RowChange::Update(update), _) => format!("update {:?}", update.key),
                (RowChange::Delete { key }, _) => format!("delete {key:?}"),
                (change, source) => panic!("{change:?} came from {source:?}"),
            })
            .collect()
    }

    #[test]
    fn undo_after_a_b_c_restores_b() {
        let mut t = TabChangeTracker::default();
        edit(&mut t, 1, "a", "b");
        edit(&mut t, 1, "a", "c");

        let undone = t.undo();

        assert_eq!(undone.map(|delta| delta.changed), Some(vec![rk(&[Value::Int(1)])]));
        assert_eq!(pending(&t, 1), text("b"));
        assert_eq!(t.cell_state(&rk(&[Value::Int(1)]), 1), CellState::Modified);
        assert_eq!(t.pending_count(), 1);
    }

    #[test]
    fn undo_after_a_b_a_restores_b() {
        let mut t = TabChangeTracker::default();
        edit(&mut t, 1, "a", "b");
        edit(&mut t, 1, "a", "a");
        assert_eq!(t.pending_count(), 0);

        let _ = t.undo();

        assert_eq!(pending(&t, 1), text("b"));
        assert_eq!(t.pending_count(), 1);
    }

    #[test]
    fn redo_after_undo_reapplies_c() {
        let mut t = TabChangeTracker::default();
        edit(&mut t, 1, "a", "b");
        edit(&mut t, 1, "a", "c");
        let _ = t.undo();

        let redone = t.redo();

        assert_eq!(redone.map(|delta| delta.pending_count), Some(1));
        assert_eq!(pending(&t, 1), text("c"));
        let _ = t.undo();
        let _ = t.undo();
        assert_eq!(pending(&t, 1), text("a"));
        assert_eq!(t.pending_count(), 0);
    }

    #[test]
    fn new_edit_after_undo_clears_redo() {
        let mut t = TabChangeTracker::default();
        edit(&mut t, 1, "a", "b");
        edit(&mut t, 1, "a", "c");
        let _ = t.undo();

        edit(&mut t, 1, "a", "d");

        assert!(!t.can_redo());
        assert!(t.redo().is_none());
        assert_eq!(pending(&t, 1), text("d"));
        let _ = t.undo();
        assert_eq!(pending(&t, 1), text("b"));
    }

    #[test]
    fn undo_delete_restores_prior_mark_absence() {
        let mut t = TabChangeTracker::default();
        let marked_twice = rk(&[Value::Int(1)]);
        let marked_once = rk(&[Value::Int(2)]);
        delete(&mut t, marked_twice.clone(), vec![Value::Int(1)]);
        delete(&mut t, marked_twice.clone(), vec![Value::Int(1)]);
        delete(&mut t, marked_once.clone(), vec![Value::Int(2)]);

        let _ = t.undo();
        assert_eq!(t.row_state(&marked_once), RowState::Clean);
        let _ = t.undo();
        assert_eq!(t.row_state(&marked_twice), RowState::PendingDelete);
        let _ = t.undo();
        assert_eq!(t.row_state(&marked_twice), RowState::Clean);
        assert_eq!(t.pending_count(), 0);
    }

    #[test]
    fn draft_cell_undo_restores_previous_draft_value() {
        let mut t = TabChangeTracker::default();
        let draft_id = insert(&mut t, vec![Value::Null, text("a")]);
        let _ = t.apply(TrackerEdit::DraftCell {
            draft_id,
            col: 1,
            input: CellInput::Value(text("b")),
        });
        let _ = t.apply(TrackerEdit::DraftCell {
            draft_id,
            col: 1,
            input: CellInput::Value(text("c")),
        });

        let undone = t.undo();

        assert_eq!(undone.map(|delta| delta.changed), Some(vec![RowKey::Draft(draft_id)]));
        assert_eq!(t.drafts()[0].cells[1], CellInput::Value(text("b")));
        let redone = t.redo().map(|delta| delta.changed);
        assert_eq!(redone, Some(vec![RowKey::Draft(draft_id)]));
        assert_eq!(t.drafts()[0].cells[1], CellInput::Value(text("c")));
    }

    #[test]
    fn change_set_orders_rows_by_last_touch() {
        let mut t = TabChangeTracker::default();
        let columns = vec![pk_col("id"), data_col("name")];
        edit(&mut t, 1, "a", "b");
        let draft_id = insert(&mut t, vec![Value::Null, text("draft")]);
        delete(&mut t, rk(&[Value::Int(3)]), vec![Value::Int(3)]);
        edit(&mut t, 2, "a", "b");
        // Row 1 moves behind everything it was ahead of.
        edit(&mut t, 1, "a", "c");

        assert_eq!(
            script(&t, &columns),
            vec![
                format!("insert {draft_id}"),
                "delete [Int(3)]".to_owned(),
                "update [Int(2)]".to_owned(),
                "update [Int(1)]".to_owned(),
            ]
        );

        // Undo puts the row's touch back with its value.
        let _ = t.undo();
        assert_eq!(script(&t, &columns)[0], "update [Int(1)]");
    }

    #[test]
    fn change_set_places_delete_before_later_insert() {
        let mut t = TabChangeTracker::default();
        let columns = vec![pk_col("id"), data_col("email")];
        delete(&mut t, rk(&[Value::Int(1)]), vec![Value::Int(1), text("a")]);
        let draft_id = insert(&mut t, vec![Value::Null, text("a")]);

        let (tracked, plan) = plan(&t, &columns);

        let sql: Vec<&str> = plan.batch.steps.iter().map(|step| step.statement.sql()).collect();
        assert!(sql[0].starts_with("DELETE"), "{sql:?}");
        assert!(sql[1].starts_with("INSERT"), "{sql:?}");
        assert!(matches!(
            plan.origin(1).and_then(|change| tracked.source(change)),
            Some(StatementSource::Insert { draft_id: id }) if id == draft_id
        ));
    }

    #[test]
    fn a_draft_edited_after_a_delete_saves_after_it() {
        let mut t = TabChangeTracker::default();
        let columns = vec![pk_col("id"), data_col("email")];
        let draft_id = insert(&mut t, vec![Value::Null, Value::Null]);
        delete(&mut t, rk(&[Value::Int(1)]), vec![Value::Int(1), text("a")]);
        let _ = t.apply(TrackerEdit::DraftCell {
            draft_id,
            col: 1,
            input: CellInput::Value(text("a")),
        });

        assert_eq!(
            script(&t, &columns),
            vec!["delete [Int(1)]".to_owned(), format!("insert {draft_id}")]
        );
    }

    #[test]
    fn undo_and_redo_of_a_draft_edit_put_its_touch_back() {
        let mut t = TabChangeTracker::default();
        let columns = vec![pk_col("id"), data_col("email")];
        let draft_id = insert(&mut t, vec![Value::Null, Value::Null]);
        delete(&mut t, rk(&[Value::Int(1)]), vec![Value::Int(1), text("a")]);
        let _ = t.apply(TrackerEdit::DraftCell {
            draft_id,
            col: 1,
            input: CellInput::Value(text("a")),
        });
        let edited = vec!["delete [Int(1)]".to_owned(), format!("insert {draft_id}")];
        assert_eq!(script(&t, &columns), edited);

        let _ = t.undo();
        assert_eq!(
            script(&t, &columns),
            vec![format!("insert {draft_id}"), "delete [Int(1)]".to_owned()]
        );

        let _ = t.redo();
        assert_eq!(script(&t, &columns), edited);
    }

    #[test]
    fn undo_and_redo_of_a_cell_edit_put_its_touch_back() {
        let mut t = TabChangeTracker::default();
        let columns = vec![pk_col("id"), data_col("name")];
        edit(&mut t, 1, "a", "b");
        delete(&mut t, rk(&[Value::Int(2)]), vec![Value::Int(2), text("a")]);
        edit(&mut t, 1, "a", "c");
        let edited = vec!["delete [Int(2)]".to_owned(), "update [Int(1)]".to_owned()];
        assert_eq!(script(&t, &columns), edited);

        let _ = t.undo();
        assert_eq!(
            script(&t, &columns),
            vec!["update [Int(1)]".to_owned(), "delete [Int(2)]".to_owned()]
        );

        let _ = t.redo();
        assert_eq!(script(&t, &columns), edited);
        assert_eq!(pending(&t, 1), text("c"));
    }

    #[test]
    fn change_set_identical_across_trackers() {
        let columns = vec![pk_col("id"), data_col("name")];
        // Every tracker's maps get their own hash seed, so with this
        // many rows two trackers iterate them in different orders.
        let edit_script = |t: &mut TabChangeTracker| {
            for id in (0..40).rev() {
                match id % 3 {
                    0 => delete(t, rk(&[Value::Int(id)]), vec![Value::Int(id)]),
                    _ => t.apply(TrackerEdit::Cell {
                        row_key: rk(&[Value::Int(id)]),
                        col: 1,
                        original: text("a"),
                        value: CellInput::Value(text("b")),
                    }),
                };
            }
            let _ = t.apply(TrackerEdit::InsertDrafts {
                rows: vec![vec![CellInput::Value(Value::Null), CellInput::Value(text("draft"))]],
            });
        };
        let mut first = TabChangeTracker::default();
        let mut second = TabChangeTracker::default();
        edit_script(&mut first);
        edit_script(&mut second);

        let mut edit_order: Vec<String> = (0..40)
            .rev()
            .map(|id| match id % 3 {
                0 => format!("delete [Int({id})]"),
                _ => format!("update [Int({id})]"),
            })
            .collect();
        edit_order.push("insert 0".to_owned());

        assert_eq!(script(&first, &columns), edit_order);
        assert_eq!(script(&second, &columns), edit_order);
    }

    #[test]
    fn deleted_row_emits_only_delete() {
        let mut t = TabChangeTracker::default();
        let columns = vec![pk_col("id"), data_col("name")];
        edit(&mut t, 1, "a", "b");
        delete(&mut t, rk(&[Value::Int(1)]), vec![Value::Int(1), text("a")]);

        assert_eq!(script(&t, &columns), vec!["delete [Int(1)]".to_owned()]);

        // Undoing the delete brings the edit back into the save.
        let _ = t.undo();
        assert_eq!(script(&t, &columns), vec!["update [Int(1)]".to_owned()]);
    }

    #[test]
    fn a_failing_step_maps_back_to_the_row_that_made_it() {
        let mut t = TabChangeTracker::default();
        let columns = vec![pk_col("id"), data_col("name")];
        let doomed = rk(&[Value::Int(9)]);
        t.apply(TrackerEdit::InsertDrafts {
            rows: vec![vec![
                CellInput::Value(Value::Null),
                CellInput::Value(Value::Text("draft".into())),
            ]],
        });
        delete(
            &mut t,
            doomed.clone(),
            vec![Value::Int(9), Value::Text("doomed".into())],
        );

        let (tracked, plan) = plan(&t, &columns);

        let failing = plan.origin(1).and_then(|origin| tracked.source(origin));
        assert!(matches!(failing, Some(StatementSource::Delete { row_key }) if row_key == doomed));
        assert!(plan.origin(2).is_none());
    }

    #[test]
    fn an_update_sets_only_the_moved_cell_and_keys_on_the_whole_primary_key() {
        let mut t = TabChangeTracker::default();
        let columns = vec![pk_col("a"), pk_col("b"), data_col("name")];
        let key = RowKey::from_pk_values(&[Value::Int(1), Value::Int(2)]).unwrap();
        t.apply(TrackerEdit::Cell {
            row_key: key,
            col: 2,
            original: Value::Text("old".into()),
            value: CellInput::Value(Value::Text("new".into())),
        });

        let tracked = t.change_set(&columns).unwrap();

        assert_eq!(
            tracked.changes.changes,
            vec![RowChange::Update(RowUpdate {
                key: vec![Value::Int(1), Value::Int(2)],
                assignments: vec![(2, CellInput::Value(Value::Text("new".into())))],
                read: vec![(2, Value::Text("old".into()))],
            })]
        );
        assert_eq!(
            pk_identity(&columns),
            RowIdentity::UniqueKey {
                columns: vec!["a".to_owned(), "b".to_owned()]
            }
        );
    }

    #[test]
    fn a_change_set_carries_each_edited_cells_read_value() {
        let mut t = TabChangeTracker::default();
        let columns = vec![pk_col("id"), data_col("qty"), data_col("price")];
        let key = RowKey::from_pk_values(&[Value::Int(1)]).unwrap();
        for (col, original, value) in [
            (2, Value::Float64(2.5), Value::Float64(3.5)),
            (1, Value::Int32(3), Value::Int(4)),
        ] {
            t.apply(TrackerEdit::Cell {
                row_key: key.clone(),
                col,
                original,
                value: CellInput::Value(value),
            });
        }

        let tracked = t.change_set(&columns).unwrap();

        assert_eq!(
            tracked.changes.changes,
            vec![RowChange::Update(RowUpdate {
                key: vec![Value::Int(1)],
                assignments: vec![
                    (1, CellInput::Value(Value::Int(4))),
                    (2, CellInput::Value(Value::Float64(3.5))),
                ],
                read: vec![(1, Value::Int32(3)), (2, Value::Float64(2.5))],
            })]
        );

        t.apply(TrackerEdit::Cell {
            row_key: key,
            col: 1,
            original: Value::Int32(3),
            value: CellInput::Value(Value::Int(3)),
        });
        assert_eq!(
            t.change_set(&columns).unwrap().changes.changes,
            vec![RowChange::Update(RowUpdate {
                key: vec![Value::Int(1)],
                assignments: vec![(2, CellInput::Value(Value::Float64(3.5)))],
                read: vec![(2, Value::Float64(2.5))],
            })],
            "an int32 edited back to its number stayed an edit"
        );
    }

    // A test fixture stands in for the catalogue, which is where a default expression comes from.
    #[test]
    fn a_draft_leaves_server_filled_columns_to_the_server() {
        let mut t = TabChangeTracker::default();
        let mut stamped = data_col("created_at");
        stamped.default =
            crate::column::ColumnDefault::Expression(crate::column::SqlExpression::from_catalog_text("now()"));
        let columns = vec![pk_col("id"), data_col("name"), stamped];
        let mut cells: Vec<CellInput> = columns.iter().map(new_draft_cell).collect();
        cells[1] = CellInput::Value(Value::Text("draft".into()));
        let draft_id = match t
            .apply(TrackerEdit::InsertDrafts { rows: vec![cells] })
            .inserted_drafts
            .as_slice()
        {
            [draft_id] => *draft_id,
            other => panic!("an insert adds one draft row: {other:?}"),
        };

        let tracked = t.change_set(&columns).unwrap();

        assert_eq!(
            tracked.changes.changes,
            vec![RowChange::Insert {
                cells: vec![
                    CellInput::Default,
                    CellInput::Value(Value::Text("draft".into())),
                    CellInput::Default
                ]
            }]
        );

        // NULL set on purpose is not the default.
        let _ = t.apply(TrackerEdit::DraftCell {
            draft_id,
            col: 2,
            input: CellInput::Value(Value::Null),
        });
        assert_eq!(
            t.draft_cells(draft_id, &columns).map(|cells| cells[2].clone()),
            Some(CellInput::Value(Value::Null))
        );
    }

    #[test]
    fn a_draft_leaves_an_auto_increment_column_to_the_server() {
        let mut t = TabChangeTracker::default();
        let columns = vec![pk_col("id"), data_col("name")];
        let draft_id = insert(&mut t, vec![Value::Int(42), Value::Text("draft".into())]);

        let tracked = t.change_set(&columns).unwrap();

        let expected = vec![CellInput::Default, CellInput::Value(Value::Text("draft".into()))];
        assert_eq!(
            tracked.changes.changes,
            vec![RowChange::Insert {
                cells: expected.clone()
            }]
        );
        assert_eq!(t.draft_cells(draft_id, &columns), Some(expected));
    }

    #[test]
    fn a_table_without_a_primary_key_cannot_save_an_update() {
        let mut t = TabChangeTracker::default();
        let columns = vec![data_col("name")];
        t.apply(TrackerEdit::Cell {
            row_key: rk(&[Value::Int(1)]),
            col: 0,
            original: Value::Text("a".into()),
            value: CellInput::Value(Value::Text("b".into())),
        });

        assert!(matches!(t.change_set(&columns), Err(BuildSqlError::NoRowIdentity)));
    }

    #[test]
    fn discard_draft_removes_insert_and_clears_undo() {
        let mut t = TabChangeTracker::default();
        let draft_id = insert(&mut t, vec![Value::Null, Value::Text("hi".into())]);
        // Edit the draft so undo stack has a CellEdit on top of Insert.
        t.apply(TrackerEdit::DraftCell {
            draft_id,
            col: 1,
            input: CellInput::Value(Value::Text("edited".into())),
        });
        assert_eq!(t.drafts().len(), 1);
        assert!(t.can_undo());

        let removed = drop_drafts(&mut t, vec![draft_id]);

        assert_eq!(removed.removed_drafts, vec![draft_id]);
        assert!(t.drafts().is_empty(), "draft must be gone");
        assert!(!t.can_undo(), "undo entries scoped to the draft must be cleared");
        assert_eq!(t.pending_count(), 0, "no pending state after discard");
    }

    #[test]
    fn discard_draft_no_op_for_unknown_id() {
        let mut t = TabChangeTracker::default();
        let delta = drop_drafts(&mut t, vec![99_999]);

        assert!(delta.removed_drafts.is_empty());
        assert_eq!(delta.pending_count, 0);
        assert!(!t.can_undo());
    }

    #[test]
    fn discard_draft_leaves_other_drafts_intact() {
        let mut t = TabChangeTracker::default();
        let a = insert(&mut t, vec![Value::Int(1)]);
        let b = insert(&mut t, vec![Value::Int(2)]);
        assert_eq!(t.drafts().len(), 2);
        assert_eq!(drop_drafts(&mut t, vec![a]).pending_count, 1);
        assert_eq!(t.drafts().len(), 1);
        assert_eq!(t.drafts()[0].draft_id, b);
        // The remaining draft is still undoable on its own.
        assert!(t.can_undo());
    }

    #[test]
    fn the_largest_paste_reads_back_and_undoes_without_a_scan_per_draft() {
        let mut t = TabChangeTracker::default();
        let rows = (0..crate::import::MAX_PASTED_ROWS)
            .map(|row| vec![CellInput::Value(Value::Int(row as i64))])
            .collect();
        let drafts = t.apply(TrackerEdit::InsertDrafts { rows }).inserted_drafts;

        let started = std::time::Instant::now();
        let read = drafts
            .iter()
            .filter(|draft_id| t.draft_values(**draft_id).is_some())
            .count();
        assert!(t.undo().is_some());
        let elapsed = started.elapsed();

        assert_eq!(read, crate::import::MAX_PASTED_ROWS);
        assert!(t.drafts().is_empty());
        assert!(elapsed < std::time::Duration::from_secs(2), "took {elapsed:?}");
    }

    #[test]
    fn deleting_the_largest_paste_takes_one_pass_and_its_undo_entry() {
        let mut t = TabChangeTracker::default();
        let rows = (0..crate::import::MAX_PASTED_ROWS)
            .map(|row| vec![CellInput::Value(Value::Int(row as i64))])
            .collect();
        let drafts = t.apply(TrackerEdit::InsertDrafts { rows }).inserted_drafts;
        // Select All reads the drafts as the grid shows them, newest on top.
        let selected: Vec<u64> = drafts.iter().rev().copied().collect();

        let started = std::time::Instant::now();
        let deleted = drop_drafts(&mut t, selected.clone());
        let elapsed = started.elapsed();

        assert_eq!(deleted.removed_drafts, selected);
        assert_eq!(deleted.changed.len(), crate::import::MAX_PASTED_ROWS);
        assert_eq!(deleted.pending_count, 0);
        assert!(t.drafts().is_empty());
        assert!(!t.can_undo(), "the paste's undo entry outlived every row it added");
        assert!(!t.can_redo());
        assert!(elapsed < std::time::Duration::from_secs(2), "took {elapsed:?}");
    }

    #[test]
    fn a_delete_drops_its_drafts_once_and_keeps_the_rest_of_their_undo_steps() {
        let mut t = TabChangeTracker::default();
        let inserted = t.apply(TrackerEdit::InsertDrafts {
            rows: (1..=4).map(|id| vec![CellInput::Value(Value::Int(id))]).collect(),
        });
        let [first, second, third, fourth] = inserted.inserted_drafts[..] else {
            panic!("four drafts: {:?}", inserted.inserted_drafts);
        };
        let _ = t.apply(TrackerEdit::DraftCell {
            draft_id: second,
            col: 0,
            input: CellInput::Value(Value::Int(20)),
        });

        let deleted = drop_drafts(&mut t, vec![third, second, third, 99_999]);

        assert_eq!(
            deleted.removed_drafts,
            vec![third, second],
            "each draft is reported once, in the order asked"
        );
        assert_eq!(
            deleted.changed,
            [third, second, 99_999].map(RowKey::Draft),
            "every row asked for draws again"
        );
        assert_eq!(t.drafts().len(), 2);
        let undone = t.undo().expect("the rest of the insert to undo");
        assert_eq!(undone.removed_drafts, vec![first, fourth]);
        assert!(!t.can_undo(), "the edit to a deleted draft stayed in the history");
    }

    #[test]
    fn one_delete_over_many_rows_is_one_undo_step() {
        let mut t = TabChangeTracker::default();
        let earlier = rk(&[Value::Int(9)]);
        delete(&mut t, earlier.clone(), vec![Value::Int(9)]);
        let keys: Vec<RowKey> = (10..70).map(|id| rk(&[Value::Int(id)])).collect();
        let draft_id = insert(&mut t, vec![Value::Null]);

        let deleted = t.apply(TrackerEdit::DeleteRows {
            persisted: keys
                .iter()
                .map(|key| (key.clone(), vec![Value::Int(0)].into()))
                .collect(),
            drafts: vec![draft_id],
        });
        assert_eq!(deleted.removed_drafts, vec![draft_id]);
        assert_eq!(deleted.changed.len(), 61);
        assert_eq!(t.pending_count(), 61);

        let undone = t.undo().expect("the delete to undo");
        assert_eq!(undone.changed, keys, "the undo left some of the rows marked");
        assert_eq!(t.pending_count(), 1);
        assert_eq!(t.row_state(&earlier), RowState::PendingDelete);
        let _ = t.redo();
        assert!(keys.iter().all(|key| t.row_state(key) == RowState::PendingDelete));
    }

    #[test]
    fn a_delete_during_a_save_holds_back_only_the_rows_in_it() {
        let columns = vec![pk_col("id"), data_col("name")];
        let mut t = saving_on(columns);
        let saved_draft = insert(&mut t, vec![Value::Null, text("a")]);
        let _batch = t.begin_save().unwrap().unwrap();
        let new_draft = insert(&mut t, vec![Value::Null, text("b")]);
        let edit = TrackerEdit::DeleteRows {
            persisted: vec![(rk(&[Value::Int(1)]), vec![Value::Int(1)].into())],
            drafts: vec![saved_draft, new_draft],
        };
        assert!(t.edit_is_in_flight(&edit));

        let delta = t.apply(edit);

        assert_eq!(delta.removed_drafts, vec![new_draft]);
        assert!(
            delta.changed.contains(&RowKey::Draft(saved_draft)),
            "the held draft is not drawn again"
        );
        assert_eq!(t.drafts().len(), 1);
        assert_eq!(t.row_state(&rk(&[Value::Int(1)])), RowState::PendingDelete);
    }

    #[test]
    fn apply_routes_each_edit_and_reports_the_rows_it_touched() {
        let mut t = TabChangeTracker::default();
        let key = rk(&[Value::Int(1)]);

        let edited = t.apply(TrackerEdit::Cell {
            row_key: key.clone(),
            col: 1,
            original: Value::Text("a".into()),
            value: CellInput::Value(Value::Text("b".into())),
        });
        let deleted = delete(&mut t, rk(&[Value::Int(2)]), vec![Value::Int(2)]);

        assert_eq!(edited.changed, vec![key]);
        assert!(edited.inserted_drafts.is_empty() && edited.removed_drafts.is_empty());
        assert_eq!(edited.pending_count, 1);
        assert_eq!(deleted.changed, vec![rk(&[Value::Int(2)])]);
        assert_eq!(deleted.pending_count, 2);
    }

    #[test]
    fn a_draft_cell_edit_updates_the_draft_row_and_undo_restores_it() {
        let mut t = TabChangeTracker::default();
        let draft_id = insert(&mut t, vec![Value::Null, Value::Text("a".into())]);

        let edited = t.apply(TrackerEdit::DraftCell {
            draft_id,
            col: 1,
            input: CellInput::Value(Value::Text("b".into())),
        });
        let undone = t.undo();

        assert_eq!(edited.changed, vec![RowKey::Draft(draft_id)]);
        assert!(edited.inserted_drafts.is_empty() && edited.removed_drafts.is_empty());
        assert_eq!(undone.map(|delta| delta.changed), Some(vec![RowKey::Draft(draft_id)]));
        assert_eq!(t.drafts()[0].cells[1], CellInput::Value(Value::Text("a".into())));
    }

    #[test]
    fn a_draft_cell_reads_from_the_tracker() {
        let mut t = TabChangeTracker::default();
        let draft_id = insert(&mut t, vec![Value::Null, Value::Text("a".into())]);
        let _ = t.apply(TrackerEdit::DraftCell {
            draft_id,
            col: 1,
            input: CellInput::Value(Value::Text("b".into())),
        });

        let overlay = t.cell_overlay(&RowKey::Draft(draft_id), 1);

        assert_eq!(overlay.pending, Some(CellInput::Value(Value::Text("b".into()))));
        assert_eq!(overlay.state, CellState::InsertDraft);
        assert_eq!(t.cell_overlay(&RowKey::Draft(draft_id), 9).pending, None);
    }

    #[test]
    fn a_draft_cell_outside_the_row_changes_nothing() {
        let mut t = TabChangeTracker::default();
        let draft_id = insert(&mut t, vec![Value::Null]);

        let delta = t.apply(TrackerEdit::DraftCell {
            draft_id,
            col: 4,
            input: CellInput::Value(Value::Int(1)),
        });

        assert_eq!(
            delta,
            TrackerDelta {
                pending_count: 1,
                ..TrackerDelta::default()
            }
        );
        assert_eq!(delta.pending_count, 1);
    }

    #[test]
    fn undo_and_redo_of_an_insert_remove_and_restore_the_draft_row() {
        let mut t = TabChangeTracker::default();
        let draft_id = insert(&mut t, vec![Value::Int(7)]);

        let undone = t.undo().expect("the insert to undo");
        let redone = t.redo().expect("the insert to redo");

        assert_eq!(
            (undone.inserted_drafts, undone.removed_drafts),
            (Vec::new(), vec![draft_id])
        );
        assert_eq!(
            (redone.inserted_drafts, redone.removed_drafts),
            (vec![draft_id], Vec::new())
        );
    }

    #[test]
    fn a_duplicate_of_more_rows_than_the_history_holds_is_one_undo_step() {
        let mut t = TabChangeTracker::default();
        let rows: Vec<Vec<CellInput>> = (0..UNDO_LIMIT + 10)
            .map(|id| vec![CellInput::Value(Value::Int(i64::try_from(id).unwrap()))])
            .collect();

        let inserted = t.apply(TrackerEdit::InsertDrafts { rows });
        let undone = t.undo().expect("the duplicate to undo");

        assert_eq!(inserted.inserted_drafts.len(), UNDO_LIMIT + 10);
        assert_eq!(undone.removed_drafts, inserted.inserted_drafts);
        assert!(t.drafts().is_empty(), "the undo left some copies behind");
        assert!(!t.can_undo());
        let redone = t.redo().expect("the duplicate to redo");
        assert_eq!(redone.inserted_drafts, inserted.inserted_drafts);
    }

    #[test]
    fn deleting_one_duplicated_draft_leaves_the_others_to_undo() {
        let mut t = TabChangeTracker::default();
        let inserted = t.apply(TrackerEdit::InsertDrafts {
            rows: (1..=3).map(|id| vec![CellInput::Value(Value::Int(id))]).collect(),
        });
        let [first, middle, last] = inserted.inserted_drafts[..] else {
            panic!("three drafts: {:?}", inserted.inserted_drafts);
        };

        let _ = drop_drafts(&mut t, vec![middle]);
        let undone = t.undo().expect("the rest of the duplicate to undo");

        assert_eq!(undone.removed_drafts, vec![first, last]);
        assert!(t.drafts().is_empty());
    }

    #[test]
    fn redo_of_a_persisted_cell_edit_leaves_the_fetched_row_alone() {
        let mut t = TabChangeTracker::default();
        let key = rk(&[Value::Int(1)]);
        t.apply(TrackerEdit::Cell {
            row_key: key.clone(),
            col: 1,
            original: Value::Text("a".into()),
            value: CellInput::Value(Value::Text("b".into())),
        });
        let _ = t.undo();

        let redone = t.redo();

        assert_eq!(
            redone.map(|delta| (delta.changed, delta.inserted_drafts, delta.removed_drafts)),
            Some((vec![key], Vec::new(), Vec::new()))
        );
    }

    #[test]
    fn discard_drops_every_draft_row_and_reports_each_touched_row_once() {
        let mut t = TabChangeTracker::default();
        let key = rk(&[Value::Int(1)]);
        t.apply(TrackerEdit::Cell {
            row_key: key.clone(),
            col: 1,
            original: Value::Int(1),
            value: CellInput::Value(Value::Int(2)),
        });
        t.apply(TrackerEdit::Cell {
            row_key: key.clone(),
            col: 2,
            original: Value::Int(3),
            value: CellInput::Value(Value::Int(4)),
        });
        let draft_id = insert(&mut t, vec![Value::Null]);

        let delta = t.discard();

        assert_eq!(delta.pending_count, 0);
        assert_eq!(delta.removed_drafts, vec![draft_id]);
        assert_eq!(delta.changed.len(), 2, "{:?}", delta.changed);
        assert!(delta.changed.contains(&key) && delta.changed.contains(&RowKey::Draft(draft_id)));
    }

    #[test]
    fn cell_overlay_shows_the_pending_value_over_the_fetched_one() {
        let mut t = TabChangeTracker::default();
        let key = rk(&[Value::Int(1)]);
        let fetched = Value::Text("a".into());
        t.apply(TrackerEdit::Cell {
            row_key: key.clone(),
            col: 1,
            original: fetched.clone(),
            value: CellInput::Value(Value::Text("b".into())),
        });

        let edited = t.cell_overlay(&key, 1);
        let untouched = t.cell_overlay(&key, 0);

        assert_eq!(edited.pending, Some(CellInput::Value(Value::Text("b".into()))));
        assert_eq!(edited.state, CellState::Modified);
        assert_eq!(untouched.pending, None, "a clean cell is drawn from its row");
        assert_eq!(untouched.state, CellState::Clean);
    }

    fn saving_on(columns: Vec<ColumnInfo>) -> TabChangeTracker {
        let mut t = TabChangeTracker::default();
        let _ = t.set_target(SaveTarget {
            table: crate::meta::TableRef::unqualified("t"),
            columns,
        });
        t
    }

    fn committed() -> SaveOutcome {
        SaveOutcome::Committed { rows: Some(1) }
    }

    fn rolled_back() -> SaveOutcome {
        SaveOutcome::RolledBack
    }

    /// Each UPDATE's assignments, by column name.
    fn assignments(t: &TabChangeTracker, columns: &[ColumnInfo]) -> Vec<(String, Value)> {
        t.change_set(columns)
            .unwrap()
            .changes
            .changes
            .into_iter()
            .flat_map(|change| match change {
                RowChange::Update(update) => update.assignments,
                other => panic!("only updates were made: {other:?}"),
            })
            .map(|(col, input)| (columns[col].name.clone(), input.value().cloned().unwrap_or(Value::Null)))
            .collect()
    }

    #[test]
    fn a_return_to_the_fetched_value_during_a_save_is_written_after_it() {
        let columns = vec![pk_col("id"), data_col("name")];
        let mut t = saving_on(columns.clone());
        edit(&mut t, 1, "a", "b");
        let batch = t.begin_save().unwrap().unwrap();
        edit(&mut t, 1, "a", "c");
        edit(&mut t, 1, "a", "a");

        let _ = t.settle_save(&committed(), batch.snapshot);

        // The save left b in the database, so the a typed while it ran
        // is a change.
        assert_eq!(assignments(&t, &columns), vec![("name".to_owned(), text("a"))]);
        assert_eq!(t.cell_state(&rk(&[Value::Int(1)]), 1), CellState::Modified);
    }

    #[test]
    fn no_edit_is_a_return_to_a_value_the_server_computed() {
        let columns = vec![pk_col("id"), data_col("name")];
        let mut t = saving_on(columns.clone());
        let now = crate::edit::CellExpression::new("NOW()", &[], &[]);
        t.apply(TrackerEdit::Cell {
            row_key: rk(&[Value::Int(1)]),
            col: 1,
            original: text("a"),
            value: CellInput::Expression(now),
        });
        let batch = t.begin_save().unwrap().unwrap();
        edit(&mut t, 1, "a", "c");
        edit(&mut t, 1, "a", "a");

        let _ = t.settle_save(&committed(), batch.snapshot);

        // The database holds what NOW() gave, not a.
        assert_eq!(assignments(&t, &columns), vec![("name".to_owned(), text("a"))]);
        edit(&mut t, 1, "a", "a");
        assert_eq!(t.pending_count(), 1);
    }

    #[test]
    fn a_return_to_the_fetched_value_during_a_save_that_rolls_back_is_no_change() {
        let columns = vec![pk_col("id"), data_col("name")];
        let mut t = saving_on(columns.clone());
        edit(&mut t, 1, "a", "b");
        let batch = t.begin_save().unwrap().unwrap();
        edit(&mut t, 1, "a", "c");
        edit(&mut t, 1, "a", "a");

        let delta = t.settle_save(&rolled_back(), batch.snapshot);

        assert_eq!(delta.pending_count, 0);
        assert_eq!(t.pending_count(), 0);
        assert_eq!(delta.changed, vec![rk(&[Value::Int(1)])]);
    }

    #[test]
    fn an_edit_that_outlives_a_save_is_measured_against_what_it_wrote() {
        let columns = vec![pk_col("id"), data_col("name")];
        let mut t = saving_on(columns.clone());
        edit(&mut t, 1, "a", "b");
        let batch = t.begin_save().unwrap().unwrap();
        edit(&mut t, 1, "a", "c");
        let _ = t.settle_save(&committed(), batch.snapshot);

        // The page read after the commit holds b.
        edit(&mut t, 1, "b", "a");
        assert_eq!(assignments(&t, &columns), vec![("name".to_owned(), text("a"))]);

        edit(&mut t, 1, "b", "b");
        assert_eq!(t.pending_count(), 0, "a return to what the save wrote stayed pending");
    }

    fn retarget(t: &mut TabChangeTracker, columns: &[ColumnInfo]) {
        let _ = t.set_target(SaveTarget {
            table: crate::meta::TableRef::unqualified("t"),
            columns: columns.to_vec(),
        });
    }

    /// The columns an edit left behind when a save is refused for it.
    fn columns_changed(t: &mut TabChangeTracker) -> Vec<String> {
        match t.begin_save() {
            Err(TrackerRejection::ColumnsChanged(columns)) => columns,
            other => panic!("expected ColumnsChanged: {other:?}"),
        }
    }

    #[test]
    fn an_edit_follows_its_column_when_another_is_dropped() {
        let before = vec![pk_col("id"), data_col("nickname"), data_col("name"), data_col("email")];
        let after = vec![pk_col("id"), data_col("name"), data_col("email")];
        let mut t = saving_on(before);
        t.apply(TrackerEdit::Cell {
            row_key: rk(&[Value::Int(1)]),
            col: 2,
            original: text("Ada"),
            value: CellInput::Value(text("Grace")),
        });

        retarget(&mut t, &after);

        assert_eq!(assignments(&t, &after), vec![("name".to_owned(), text("Grace"))]);
        assert_eq!(pending_at(&t, 1, 1), text("Grace"));
        assert_eq!(t.cell_state(&rk(&[Value::Int(1)]), 2), CellState::Clean);
    }

    #[test]
    fn a_draft_follows_its_columns_when_one_is_added_and_one_dropped() {
        let before = vec![pk_col("id"), data_col("nickname"), data_col("name")];
        let after = vec![pk_col("id"), data_col("name"), data_col("email")];
        let mut t = saving_on(before);
        let draft_id = insert(&mut t, vec![Value::Null, Value::Null, text("Ada")]);

        retarget(&mut t, &after);

        assert_eq!(
            t.draft_values(draft_id),
            Some(vec![Value::Null, text("Ada"), Value::Null])
        );
    }

    #[test]
    fn an_edit_to_a_dropped_column_refuses_the_save() {
        let before = vec![pk_col("id"), data_col("nickname"), data_col("name")];
        let after = vec![pk_col("id"), data_col("name")];
        let mut t = saving_on(before);
        t.apply(TrackerEdit::Cell {
            row_key: rk(&[Value::Int(1)]),
            col: 1,
            original: text("ada"),
            value: CellInput::Value(text("countess")),
        });
        edit(&mut t, 2, "Grace", "Hopper");

        retarget(&mut t, &after);

        assert!(columns_changed(&mut t).contains(&"nickname".to_owned()));
        assert_eq!(t.pending_count(), 2, "an edit nothing can save was dropped");
        assert_eq!(t.pending_state(), PendingState::Unsaved);
    }

    #[test]
    fn a_draft_with_a_value_in_a_dropped_column_refuses_the_save() {
        let before = vec![pk_col("id"), data_col("nickname"), data_col("name")];
        let after = vec![pk_col("id"), data_col("name")];
        let mut t = saving_on(before);
        let _ = insert(&mut t, vec![Value::Null, text("ada"), text("Ada")]);

        retarget(&mut t, &after);

        assert!(columns_changed(&mut t).contains(&"nickname".to_owned()));
        assert_eq!(t.pending_count(), 1);
    }

    #[test]
    fn an_edit_that_no_longer_fits_a_retyped_column_refuses_the_save() {
        let before = vec![pk_col("id"), test_column("score", "text")];
        let after = vec![pk_col("id"), test_column("score", "integer")];
        let mut t = saving_on(before);
        t.apply(TrackerEdit::Cell {
            row_key: rk(&[Value::Int(1)]),
            col: 1,
            original: text("1"),
            value: CellInput::Value(text("high")),
        });

        retarget(&mut t, &after);

        assert!(columns_changed(&mut t).contains(&"score".to_owned()));
    }

    #[test]
    fn an_edit_that_still_fits_a_retyped_column_saves() {
        let before = vec![pk_col("id"), test_column("score", "integer")];
        let after = vec![pk_col("id"), test_column("score", "bigint")];
        let mut t = saving_on(before);
        t.apply(TrackerEdit::Cell {
            row_key: rk(&[Value::Int(1)]),
            col: 1,
            original: Value::Int(1),
            value: CellInput::Value(Value::Int(2)),
        });

        retarget(&mut t, &after);

        assert_eq!(assignments(&t, &after), vec![("score".to_owned(), Value::Int(2))]);
        assert!(t.begin_save().is_ok_and(|batch| batch.is_some()));
    }

    #[test]
    fn a_new_primary_key_refuses_edits_to_rows_named_by_the_old_one() {
        let before = vec![pk_col("id"), test_column("legacy_id", "integer"), data_col("name")];
        let mut legacy_key = test_column("legacy_id", "integer");
        legacy_key.primary_key = true;
        let mut plain_id = test_column("id", "integer");
        plain_id.nullable = false;
        let after = vec![plain_id, legacy_key, data_col("name")];
        let mut t = saving_on(before);
        t.apply(TrackerEdit::Cell {
            row_key: rk(&[Value::Int(1)]),
            col: 2,
            original: text("Ada"),
            value: CellInput::Value(text("Grace")),
        });
        delete(
            &mut t,
            rk(&[Value::Int(2)]),
            vec![Value::Int(2), Value::Int(9), text("Bob")],
        );

        retarget(&mut t, &after);

        assert_eq!(t.begin_save().err(), Some(TrackerRejection::KeyChanged));
        assert_eq!(t.pending_count(), 2);
    }

    #[test]
    fn undo_after_a_column_is_dropped_steps_back_on_the_moved_column() {
        let before = vec![pk_col("id"), data_col("nickname"), data_col("name")];
        let after = vec![pk_col("id"), data_col("name")];
        let mut t = saving_on(before);
        t.apply(TrackerEdit::Cell {
            row_key: rk(&[Value::Int(1)]),
            col: 2,
            original: text("Ada"),
            value: CellInput::Value(text("Grace")),
        });
        t.apply(TrackerEdit::Cell {
            row_key: rk(&[Value::Int(1)]),
            col: 2,
            original: text("Ada"),
            value: CellInput::Value(text("Hopper")),
        });
        retarget(&mut t, &after);

        let _ = t.undo();

        assert_eq!(assignments(&t, &after), vec![("name".to_owned(), text("Grace"))]);
        let _ = t.redo();
        assert_eq!(assignments(&t, &after), vec![("name".to_owned(), text("Hopper"))]);
    }

    #[test]
    fn discard_drops_an_edit_the_columns_left_behind() {
        let before = vec![pk_col("id"), data_col("nickname")];
        let after = vec![pk_col("id")];
        let mut t = saving_on(before);
        t.apply(TrackerEdit::Cell {
            row_key: rk(&[Value::Int(1)]),
            col: 1,
            original: text("ada"),
            value: CellInput::Value(text("countess")),
        });
        retarget(&mut t, &after);

        let _ = t.discard();

        assert_eq!(t.pending_count(), 0);
        assert!(matches!(t.begin_save(), Ok(None)));
    }

    /// The cell as the grid draws it at `col`, over a fetched "Ada".
    fn pending_at(t: &TabChangeTracker, id: i64, col: usize) -> Value {
        t.cell_overlay(&rk(&[Value::Int(id)]), col).shown(text("Ada"))
    }

    #[test]
    fn a_failed_row_keeps_its_mark_until_it_is_changed() {
        let mut t = TabChangeTracker::default();
        let failed = rk(&[Value::Int(1)]);
        let other = rk(&[Value::Int(2)]);
        t.apply(TrackerEdit::Cell {
            row_key: failed.clone(),
            col: 1,
            original: text("a"),
            value: CellInput::Value(text("b")),
        });

        let marked = t.mark_error_row(failed.clone());
        assert_eq!(marked.changed, std::slice::from_ref(&failed));
        let _ = t.apply(TrackerEdit::Cell {
            row_key: other,
            col: 1,
            original: text("c"),
            value: CellInput::Value(text("d")),
        });
        assert!(t.is_error_row(&failed), "an edit of another row took the mark off");

        let _ = t.apply(TrackerEdit::Cell {
            row_key: failed.clone(),
            col: 1,
            original: text("a"),
            value: CellInput::Value(text("e")),
        });
        assert!(!t.is_error_row(&failed));
    }

    #[test]
    fn undo_and_discard_of_the_failed_row_take_its_mark_off() {
        let mut t = TabChangeTracker::default();
        let failed = rk(&[Value::Int(1)]);
        t.apply(TrackerEdit::Cell {
            row_key: failed.clone(),
            col: 1,
            original: text("a"),
            value: CellInput::Value(text("b")),
        });
        let _ = t.mark_error_row(failed.clone());

        let _ = t.undo();
        assert!(!t.is_error_row(&failed), "an undo of the row left it marked");

        let draft = RowKey::Draft(insert(&mut t, vec![Value::Null, text("x")]));
        let _ = t.mark_error_row(draft.clone());
        let _ = t.discard();
        assert!(!t.is_error_row(&draft), "a discard left a row marked");
    }

    #[test]
    fn a_new_failed_row_takes_the_mark_and_redraws_the_one_it_replaced() {
        let mut t = TabChangeTracker::default();
        let first = rk(&[Value::Int(1)]);
        let second = RowKey::Draft(3);

        assert_eq!(t.mark_error_row(first.clone()).changed, std::slice::from_ref(&first));
        assert_eq!(
            t.mark_error_row(first.clone()).changed,
            std::slice::from_ref(&first),
            "a row replaced itself"
        );
        assert_eq!(
            t.mark_error_row(second.clone()).changed,
            [second.clone(), first.clone()]
        );
        assert!(t.is_error_row(&second));
        assert!(!t.is_error_row(&first));
    }

    #[test]
    fn starting_a_save_takes_the_mark_off() {
        let mut t = saving_on(vec![pk_col("id"), data_col("name")]);
        let failed = rk(&[Value::Int(1)]);
        t.apply(TrackerEdit::Cell {
            row_key: failed.clone(),
            col: 1,
            original: text("a"),
            value: CellInput::Value(text("b")),
        });
        let _ = t.mark_error_row(failed.clone());

        assert!(t.begin_save().is_ok_and(|batch| batch.is_some()));

        assert!(!t.is_error_row(&failed));
    }

    #[test]
    fn grouped_edits_keep_the_previous_forty_nine_commands() {
        let mut tracker = TabChangeTracker::default();
        for id in 0..49 {
            edit(&mut tracker, id, "before", "older");
        }
        let delta = tracker.apply_all(
            (49..109)
                .map(|id| TrackerEdit::Cell {
                    row_key: rk(&[Value::Int(id)]),
                    col: 1,
                    original: text("before"),
                    value: CellInput::Value(text("group")),
                })
                .collect(),
        );
        assert_eq!(delta.changed.len(), 60);
        assert_eq!(tracker.undo.len(), UNDO_LIMIT);
        assert_eq!(tracker.undo().expect("the group").changed.len(), 60);
        assert_eq!(tracker.pending_count(), 49);
        for _ in 0..49 {
            assert!(tracker.undo().is_some());
        }
        assert_eq!(tracker.pending_count(), 0);
        assert!(tracker.undo().is_none());
        for _ in 0..50 {
            assert!(tracker.redo().is_some());
        }
        assert_eq!(tracker.pending_count(), 109);
    }

    #[test]
    fn deleting_a_draft_prunes_only_its_part_of_a_group() {
        let mut tracker = TabChangeTracker::default();
        let draft = insert(&mut tracker, vec![Value::Null, text("draft")]);
        tracker.apply_all(vec![
            TrackerEdit::DraftCell {
                draft_id: draft,
                col: 1,
                input: CellInput::Value(text("changed")),
            },
            TrackerEdit::Cell {
                row_key: rk(&[Value::Int(1)]),
                col: 1,
                original: text("saved"),
                value: CellInput::Value(text("changed")),
            },
        ]);
        tracker.apply(TrackerEdit::DeleteRows {
            persisted: vec![],
            drafts: vec![draft],
        });
        assert!(tracker.drafts().is_empty());
        tracker.undo().expect("the saved cell still undoes");
        assert_eq!(tracker.pending_count(), 0);
        assert!(!tracker.can_undo());
        tracker.redo().expect("the saved cell still redoes");
        assert_eq!(tracker.pending_count(), 1);
        assert!(tracker.drafts().is_empty());
    }

    #[test]
    fn a_group_follows_columns_on_undo_and_redo() {
        let mut tracker = saving_on(vec![pk_col("id"), data_col("unused"), data_col("name")]);
        tracker.apply_all(
            (1..=2)
                .map(|id| TrackerEdit::Cell {
                    row_key: rk(&[Value::Int(id)]),
                    col: 2,
                    original: text("before"),
                    value: CellInput::Value(text("after")),
                })
                .collect(),
        );
        retarget(&mut tracker, &[pk_col("id"), data_col("name")]);
        tracker.undo().expect("the moved group");
        assert_eq!(tracker.pending_count(), 0);
        tracker.redo().expect("the moved group");
        assert_eq!(tracker.pending_count(), 2);
        for id in 1..=2 {
            assert_eq!(pending_at(&tracker, id, 1), text("after"));
            assert_eq!(tracker.cell_state(&rk(&[Value::Int(id)]), 2), CellState::Clean);
        }
    }

    #[test]
    fn an_empty_or_refused_group_keeps_redo() {
        let mut tracker = saving_on(vec![pk_col("id"), data_col("name")]);
        let draft = insert(&mut tracker, vec![Value::Null, text("draft")]);
        edit(&mut tracker, 1, "before", "after");
        tracker.undo().expect("the cell edit");
        assert!(tracker.can_redo());
        let delta = tracker.apply_all(Vec::new());
        assert!(delta.changed.is_empty());
        assert!(tracker.can_redo());
        let batch = tracker.begin_save().expect("a save").expect("the draft");
        let delta = tracker.apply_all(vec![TrackerEdit::DraftCell {
            draft_id: draft,
            col: 1,
            input: CellInput::Value(text("refused")),
        }]);
        assert_eq!(delta.changed, [RowKey::Draft(draft)]);
        assert_eq!(tracker.draft_input(draft, 1), Some(CellInput::Value(text("draft"))));
        assert!(tracker.can_redo());
        tracker.settle_save(&rolled_back(), batch.snapshot);
        tracker.redo().expect("the earlier edit still redoes");
        assert_eq!(pending_at(&tracker, 1, 1), text("after"));
    }
}
