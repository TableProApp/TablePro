use std::cell::{RefCell, RefMut};
use std::rc::Rc;

use tablepro_core::dml::BuildSqlError;
use tablepro_core::edit::CellInput;
use tablepro_core::{ColumnInfo, Value};

use super::cell_overlay::{CellMarks, CellOverlay};
use super::change_tracker::{DraftRow, RowKey, RowState, TabChangeTracker, TrackedChanges};
use super::save_batch::{SaveBatch, SaveTarget};
use super::tracker_delta::TrackerDelta;
use super::tracker_edit::TrackerEdit;
use crate::workspace::{PendingState, SaveOutcome, SaveRejection, SaveSnapshot};

/// A browse tab's tracker. Each method borrows only for its own body
/// and hands back owned data, so a grid bind that runs while the
/// caller is still applying a delta never meets a held borrow.
#[derive(Debug, Clone)]
pub struct TabTrackerHandle(Rc<RefCell<TabChangeTracker>>);

impl Default for TabTrackerHandle {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(TabChangeTracker::in_app())))
    }
}

impl TabTrackerHandle {
    // Every change goes through here, so the version moves with each one.
    fn write(&self) -> RefMut<'_, TabChangeTracker> {
        let mut tracker = self.0.borrow_mut();
        tracker.note_change();
        tracker
    }

    /// Moves on every change, for a cache of what the tracker held.
    pub fn version(&self) -> u64 {
        self.0.borrow().version()
    }

    pub fn cell_overlay(&self, row_key: &RowKey, col: usize) -> CellOverlay {
        self.0.borrow().cell_overlay(row_key, col)
    }

    pub fn pending_input(&self, row_key: &RowKey, col: usize) -> Option<CellInput> {
        self.0.borrow().pending_input(row_key, col)
    }

    pub fn cell_marks(&self, row_key: &RowKey, col: usize) -> CellMarks {
        self.0.borrow().cell_marks(row_key, col)
    }

    pub fn row_state(&self, row_key: &RowKey) -> RowState {
        self.0.borrow().row_state(row_key)
    }

    pub fn pending_values(&self, row_key: &RowKey, width: usize) -> Vec<(usize, Value)> {
        self.0.borrow().pending_values(row_key, width)
    }

    #[must_use = "the grid shows stale rows until the delta is applied"]
    pub fn apply(&self, edit: TrackerEdit) -> TrackerDelta {
        self.write().apply(edit)
    }

    #[must_use = "the grid shows stale rows until the delta is applied"]
    pub fn apply_all(&self, edits: Vec<TrackerEdit>) -> TrackerDelta {
        self.write().apply_all(edits)
    }

    pub fn cell_is_saving(&self, row_key: &RowKey, col: usize) -> bool {
        self.0.borrow().cell_is_saving(row_key, col)
    }

    /// Whether `apply` would hold the edit back for the running save.
    pub fn refuses(&self, edit: &TrackerEdit) -> bool {
        self.0.borrow().edit_is_in_flight(edit)
    }

    #[must_use = "the grid shows stale rows until the delta is applied"]
    pub fn undo(&self) -> Option<TrackerDelta> {
        self.write().undo()
    }

    #[must_use = "the grid shows stale rows until the delta is applied"]
    pub fn redo(&self) -> Option<TrackerDelta> {
        self.write().redo()
    }

    pub fn pending_count(&self) -> usize {
        self.0.borrow().pending_count()
    }

    pub fn can_undo(&self) -> bool {
        self.0.borrow().can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.0.borrow().can_redo()
    }

    pub fn drafts(&self) -> Vec<DraftRow> {
        self.0.borrow().drafts().values().cloned().collect()
    }

    pub fn draft_values(&self, draft_id: u64) -> Option<Vec<Value>> {
        self.0.borrow().draft_values(draft_id)
    }

    pub fn draft_inputs(&self, draft_id: u64) -> Option<Vec<CellInput>> {
        self.0.borrow().draft_inputs(draft_id)
    }

    pub fn draft_input(&self, draft_id: u64, col: usize) -> Option<CellInput> {
        self.0.borrow().draft_input(draft_id, col)
    }

    pub fn draft_cells(&self, draft_id: u64, columns: &[ColumnInfo]) -> Option<Vec<CellInput>> {
        self.0.borrow().draft_cells(draft_id, columns)
    }

    pub fn change_set(&self, columns: &[ColumnInfo]) -> Result<TrackedChanges, BuildSqlError> {
        self.0.borrow().change_set(columns)
    }

    #[must_use = "the grid shows stale rows until the delta is applied"]
    pub fn discard(&self) -> TrackerDelta {
        self.write().discard()
    }

    #[must_use = "the grid shows stale rows until the delta is applied"]
    pub fn mark_error_row(&self, row_key: RowKey) -> TrackerDelta {
        self.write().mark_error_row(row_key)
    }

    pub fn is_error_row(&self, row_key: &RowKey) -> bool {
        self.0.borrow().is_error_row(row_key)
    }

    /// The table and columns the tab read, which every save is planned
    /// against.
    #[must_use = "the grid shows stale rows until the delta is applied"]
    pub(crate) fn set_target(&self, target: SaveTarget) -> TrackerDelta {
        self.write().set_target(target)
    }

    pub(crate) fn pending_state(&self) -> PendingState {
        self.0.borrow().pending_state().into()
    }

    pub(crate) fn preview_save(&self) -> Result<Option<(SaveTarget, TrackedChanges)>, SaveRejection> {
        self.0.borrow().preview_save().map_err(SaveRejection::from)
    }

    pub(crate) fn begin_save(&self) -> Result<Option<SaveBatch>, SaveRejection> {
        self.write().begin_save().map_err(SaveRejection::from)
    }

    #[must_use = "the grid shows stale rows until the delta is applied"]
    pub(crate) fn settle_save(&self, outcome: &SaveOutcome, snapshot: SaveSnapshot) -> TrackerDelta {
        self.write().settle_save(&outcome.core_outcome(), snapshot)
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::DriverError;
    use tablepro_core::column::{ColumnDefault, ColumnKind, ColumnType, IntegerKind, IntegerWidth};
    use tablepro_core::meta::TableRef;

    use super::*;
    use crate::services::cell_overlay::CellOverlayExt;
    use crate::workspace::{RollbackCause, UnknownCause};

    fn row(id: i64) -> RowKey {
        RowKey::from_pk_values(&[Value::Int(id)]).expect("a key")
    }

    fn integer(name: &str, primary_key: bool) -> ColumnInfo {
        let mut column_type = ColumnType::untyped_text("integer");
        column_type.kind = ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W32,
            signed: true,
        });
        ColumnInfo {
            name: name.to_owned(),
            column_type,
            nullable: false,
            primary_key,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: ColumnDefault::None,
            comment: None,
        }
    }

    /// A tracker on a two-column table, with one edit pending.
    fn edited() -> TabTrackerHandle {
        let tracker = TabTrackerHandle::default();
        let _ = tracker.set_target(SaveTarget {
            table: TableRef::unqualified("t"),
            columns: vec![integer("id", true), integer("n", false)],
        });
        edit_cell(&tracker, 1, 2);
        tracker
    }

    fn edit_cell(tracker: &TabTrackerHandle, id: i64, value: i64) {
        let _ = tracker.apply(TrackerEdit::Cell {
            row_key: row(id),
            col: 1,
            original: Value::Int(0),
            value: CellInput::Value(Value::Int(value)),
        });
    }

    fn rolled_back() -> SaveOutcome {
        SaveOutcome::RolledBack(RollbackCause::Driver(DriverError::server("no")))
    }

    #[test]
    fn a_cell_the_save_writes_is_saving_until_it_settles() {
        let tracker = edited();
        assert!(!tracker.cell_is_saving(&row(1), 1));
        let batch = tracker.begin_save().expect("a save").expect("changes to save");

        assert!(tracker.cell_is_saving(&row(1), 1));
        assert!(!tracker.cell_is_saving(&row(1), 0), "a cell the save leaves alone");
        assert!(!tracker.cell_is_saving(&row(4), 1), "a row the save leaves alone");
        let _ = tracker.settle_save(&SaveOutcome::Committed { rows: Some(1) }, batch.snapshot);
        assert!(!tracker.cell_is_saving(&row(1), 1));
    }

    #[test]
    fn frozen_tracker_rejects_begin_save() {
        let tracker = edited();
        let batch = tracker.begin_save().expect("a save").expect("changes to save");

        assert_eq!(tracker.begin_save().err(), Some(SaveRejection::AlreadySaving));
        let _ = tracker.settle_save(&SaveOutcome::Unknown(UnknownCause::Interrupted), batch.snapshot);

        assert_eq!(tracker.begin_save().err(), Some(SaveRejection::OutcomeUnknown));
        assert_eq!(
            tracker.pending_state(),
            PendingState::OutcomeUnknown(UnknownCause::Interrupted)
        );
        let _ = tracker.discard();
        assert_eq!(tracker.pending_state(), PendingState::Clean);
        assert!(matches!(tracker.begin_save(), Ok(None)));
    }

    #[test]
    fn rolled_back_keeps_dirty() {
        let tracker = edited();
        let batch = tracker.begin_save().expect("a save").expect("changes to save");
        assert_eq!(tracker.pending_state(), PendingState::Saving);

        let delta = tracker.settle_save(&rolled_back(), batch.snapshot);

        assert_eq!(delta.pending_count, 1);
        assert_eq!(tracker.pending_state(), PendingState::Unsaved);
        let again = tracker.begin_save().expect("a save").expect("changes to save");
        assert_eq!(again.changes.changes.changes, batch.changes.changes.changes);
    }

    #[test]
    fn committed_clears_only_snapshot_edits() {
        let tracker = edited();
        let _ = tracker.apply(TrackerEdit::InsertDrafts {
            rows: vec![
                vec![Value::Int(9), Value::Int(9)]
                    .into_iter()
                    .map(CellInput::Value)
                    .collect(),
            ],
        });
        let batch = tracker.begin_save().expect("a save").expect("changes to save");
        assert_eq!(batch.changes.changes.changes.len(), 2);

        // Made while the save ran: a new value for a cell in the save,
        // and an edit to another row.
        edit_cell(&tracker, 1, 3);
        edit_cell(&tracker, 4, 5);
        let delta = tracker.settle_save(&SaveOutcome::Committed { rows: Some(2) }, batch.snapshot);

        assert_eq!(delta.pending_count, 2);
        assert_eq!(delta.removed_drafts.len(), 1);
        assert!(tracker.drafts().is_empty(), "the inserted draft stayed pending");
        assert_eq!(tracker.pending_state(), PendingState::Unsaved);
        assert_eq!(tracker.cell_overlay(&row(1), 1).shown(Value::Int(0)), Value::Int(3));
        assert_eq!(tracker.cell_overlay(&row(4), 1).shown(Value::Int(0)), Value::Int(5));
    }

    #[test]
    fn an_insert_or_delete_in_flight_is_not_changed_until_it_settles() {
        let tracker = edited();
        let inserted = tracker.apply(TrackerEdit::InsertDrafts {
            rows: vec![
                vec![Value::Int(9), Value::Int(9)]
                    .into_iter()
                    .map(CellInput::Value)
                    .collect(),
            ],
        });
        let draft_id = match inserted.inserted_drafts.as_slice() {
            [draft_id] => *draft_id,
            other => panic!("an insert adds one draft row: {other:?}"),
        };
        let batch = tracker.begin_save().expect("a save").expect("changes to save");

        let typed = TrackerEdit::DraftCell {
            draft_id,
            col: 1,
            input: CellInput::Value(Value::Int(10)),
        };
        assert!(tracker.refuses(&typed));
        let held = tracker.apply(typed);
        let _ = tracker.apply(TrackerEdit::DeleteRows {
            persisted: Vec::new(),
            drafts: vec![draft_id],
        });
        assert!(tracker.undo().is_none(), "undo ran while a save was in flight");

        assert_eq!(
            held.changed,
            [RowKey::Draft(draft_id)],
            "the typed value stayed on screen"
        );
        assert!(held.inserted_drafts.is_empty() && held.removed_drafts.is_empty());

        assert_eq!(tracker.drafts()[0].cells[1], CellInput::Value(Value::Int(9)));
        let _ = tracker.settle_save(&rolled_back(), batch.snapshot);
        assert!(tracker.undo().is_some());
    }

    #[test]
    fn apply_returns_delta_with_pending_count() {
        let tracker = TabTrackerHandle::default();

        let edited = tracker.apply(TrackerEdit::Cell {
            row_key: row(1),
            col: 1,
            original: Value::Text("a".into()),
            value: CellInput::Value(Value::Text("b".into())),
        });
        let inserted = tracker.apply(TrackerEdit::InsertDrafts {
            rows: vec![
                vec![Value::Null, Value::Text("c".into())]
                    .into_iter()
                    .map(CellInput::Value)
                    .collect(),
            ],
        });

        assert_eq!(edited.changed, vec![row(1)]);
        assert_eq!(edited.pending_count, 1);
        assert_eq!(inserted.pending_count, 2);
        let [draft_id] = inserted.inserted_drafts.as_slice() else {
            panic!("an insert adds one draft row: {:?}", inserted.inserted_drafts);
        };
        assert_eq!(
            tracker.draft_values(*draft_id),
            Some(vec![Value::Null, Value::Text("c".into())])
        );
        assert_eq!(tracker.pending_count(), 2);
    }

    #[test]
    fn undo_rebinds_the_row_with_the_previous_pending_value() {
        let tracker = TabTrackerHandle::default();
        let fetched = Value::Text("a".into());
        for value in ["b", "c"] {
            let _ = tracker.apply(TrackerEdit::Cell {
                row_key: row(1),
                col: 1,
                original: fetched.clone(),
                value: CellInput::Value(Value::Text(value.into())),
            });
        }

        let undone = tracker.undo().expect("an edit to undo");

        assert_eq!(undone.changed, vec![row(1)]);
        assert_eq!(undone.pending_count, 1);
        assert_eq!(tracker.cell_overlay(&row(1), 1).shown(fetched), Value::Text("b".into()));
    }

    #[test]
    fn every_change_moves_the_version_and_a_read_does_not() {
        let tracker = TabTrackerHandle::default();
        let start = tracker.version();
        let _ = tracker.cell_marks(&row(1), 1);
        assert_eq!(tracker.version(), start);

        edit_cell(&tracker, 1, 2);
        let edited = tracker.version();
        let _ = tracker.discard();

        assert_ne!(edited, start);
        assert_ne!(
            tracker.version(),
            edited,
            "a discard whose delta nobody applies still moves it"
        );
    }

    #[test]
    fn clones_share_one_tracker() {
        let tracker = TabTrackerHandle::default();
        let grid_copy = tracker.clone();

        let _ = tracker.apply(TrackerEdit::DeleteRows {
            persisted: vec![(row(4), vec![Value::Int(4)].into())],
            drafts: Vec::new(),
        });

        assert_eq!(grid_copy.row_state(&row(4)), RowState::PendingDelete);
    }

    #[test]
    fn a_read_inside_a_delta_loop_finds_no_held_borrow() {
        let tracker = TabTrackerHandle::default();
        let delta = tracker.apply(TrackerEdit::Cell {
            row_key: row(1),
            col: 0,
            original: Value::Int(1),
            value: CellInput::Value(Value::Int(2)),
        });

        for key in &delta.changed {
            let _ = tracker.apply(TrackerEdit::DeleteRows {
                persisted: vec![(key.clone(), vec![Value::Int(1)].into())],
                drafts: Vec::new(),
            });
            assert_eq!(tracker.cell_overlay(key, 0).shown(Value::Int(1)), Value::Int(2));
        }
    }
}
