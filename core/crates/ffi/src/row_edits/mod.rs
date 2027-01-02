use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use tablepro_core::browse::exact_key_position;
use tablepro_core::column::{ColumnInfo, ColumnKind, ResultColumn, TemporalZone};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::edit::{
    CellInput, EditContext, EditParseError, EditText, ResultLock, edit_text_with, new_draft_cell, read_only_reason_for,
    result_source, result_target, value_for_column,
};
use tablepro_core::edits::{
    RowKey, RowState, SaveOutcome, StatementSource, TabChangeTracker, TrackedChanges, TrackerEdit, TrackerRejection,
    UnknownCause, pk_identity,
};
use tablepro_core::meta::{RowIdentity, TableRef};
use tablepro_core::save::{SavePlan, plan_save};
use tablepro_core::{CommitResolution, DriverError, ErrorCategory, Value, WriteReport};
use tablepro_session::runtime::Tasks;
use tablepro_session::{OperationError, Session};

use crate::cancel_token::{CancelToken, token};
use crate::catalog::TableName;
use crate::error::{CoreError, ErrorInfo};
use crate::results::{CellBytes, ResultSet, ResultStore, ValueKind};
use crate::runtime::on_runtime;
use crate::ui_model::ChangeSummaryInfo;

mod copy;
#[cfg(all(test, feature = "engines"))]
mod exact_key_tests;
mod paste;
mod save;
mod values;

pub use paste::{PasteRead, PasteSource, PastedRows, paste_byte_limit};
use save::planned;
pub(crate) use save::{resolve_commit, save_gate};
use values::{
    cell_input, check_bytes, copied_back, copied_value, copies_exactly, editable, editable_in_new_row,
    filled_by_server, key_value, not_copyable, pending_cell, takes_default, typed_read, unread_original, unwritable,
};

// Tells one editor's pasted rows from another's.
static NEXT_EDITOR: AtomicU64 = AtomicU64::new(1);

// What the user put in a cell. An empty text means what `parse_edit_text` says it means for the column.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CellEdit {
    Text { text: String },
    Null,
    // The server's value: an insert leaves the column out, an update sets it to DEFAULT.
    Default,
    // The double this text names, where `PendingCell::float` marks one: there typed text binds as text, so a REAL put
    // back as typed would come back as TEXT. Any other column parses it as typed.
    Float { value: String },
    // A value as the row it came from stores it, where `PendingCell::storage` or a key picked from another table says so:
    // a column of no declared type would keep a typed 5 as the text '5', which is not equal to the number.
    Stored { value: String, storage: StorageClass },
    // The value a toggle picked: a boolean whatever the cell holds, where the text would stay text over text in a
    // document store's sampled column.
    Toggle { value: bool },
    // Raw bytes for a binary column, loaded from a file or restored from a pending edit.
    Bytes { bytes: Vec<u8> },
}

// How a value is kept, which only a column that takes any type has to be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum StorageClass {
    // As the column's own type reads the text.
    Declared,
    Integer,
    Real,
    Text,
}

// Why no row of the table, of the page or of the query result can be changed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EditLock {
    ReadOnlyConnection,
    NoPrimaryKey,
    // A key the page holds cannot be named exactly, such as a float or PostgreSQL's server text for a date.
    KeyUnreadable { column: String },
    // The page was read with other columns than the editor's catalog.
    ColumnsChanged,
    // A query result's statement is not one SELECT (core ADR 0015).
    NotOneSelect,
    // A join, a subquery or a CTE.
    MoreThanOneTable,
    // DISTINCT, GROUP BY or an aggregate, so a row is not one row of the table.
    Collapsed,
    // The driver traced no column to the statement's table: a view, a temporary table, or an engine that reports none.
    Untraced,
    // The result leaves out part of the table's primary key.
    KeyNotShown,
}

impl From<ResultLock> for EditLock {
    fn from(lock: ResultLock) -> Self {
        match lock {
            ResultLock::NotOneSelect => Self::NotOneSelect,
            ResultLock::MoreThanOneTable => Self::MoreThanOneTable,
            ResultLock::Collapsed => Self::Collapsed,
            ResultLock::Untraced => Self::Untraced,
            ResultLock::NoPrimaryKey => Self::NoPrimaryKey,
            ResultLock::KeyNotShown => Self::KeyNotShown,
            ResultLock::ColumnsChanged => Self::ColumnsChanged,
        }
    }
}

// The grid's rules: a saved row's key and a column the server fills are locked, a new row may set its key.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EditColumnInfo {
    pub name: String,
    pub editable: bool,
    pub editable_in_new_row: bool,
    // What a new row holds until the user types: the server's value where it has one, else NULL.
    pub new_row: CellEdit,
    pub nullable: bool,
    pub primary_key: bool,
    pub takes_empty: bool,
    // A saved row's cell can be set to DEFAULT: a declared default, on an engine whose UPDATE takes one.
    pub takes_default: bool,
    // A binary column whose value can be replaced from a file with `CellEdit::Bytes` (a saved row also checks `!primary_key`).
    pub takes_bytes: bool,
    // What the column holds, so the app can offer an editor for it, such as a toggle for a boolean.
    pub kind: ValueKind,
    // An enum's or a set's labels in the type's order; empty for every other column.
    pub labels: Vec<String>,
    // A MySQL SET: the value is any combination of the labels.
    pub multiple: bool,
    // A typed time or timestamp is refused without its offset, as for PostgreSQL's timestamptz.
    pub needs_offset: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EditStart {
    // The whole value, never the grid's cut text; empty for NULL.
    Editable { text: String, is_null: bool },
    ReadOnly,
}

// A pending cell as the grid draws it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PendingKind {
    Value,
    Null,
    Default,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PendingCell {
    pub kind: PendingKind,
    // The whole value as text, empty for NULL and DEFAULT; where `byte_length` is set, only its first bytes in hex.
    pub text: String,
    // A double where `keeps_float_storage` holds, which its text would put back as TEXT: `CellEdit::Float` keeps it.
    pub float: bool,
    // A boolean in a boolean column, which its text would put back as text over text: `CellEdit::Toggle` keeps it.
    pub toggle: bool,
    // What a column of any type keeps the value as, which its text does not say: `CellEdit::Stored` puts it back.
    pub storage: StorageClass,
    // The whole length of a value in a binary column: `pending_bytes` reads it and `CellEdit::Bytes` puts it back.
    pub byte_length: Option<u64>,
}

// One pending cell of a data row, by its place in the result set.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OverlayCell {
    pub row: u64,
    pub column: u32,
    pub cell: PendingCell,
}

// A new row's cells, one per table column, in the table's order.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OverlayRow {
    pub cells: Vec<PendingCell>,
}

// The pending edits over one result set, keyed by place so the grid draws them with no key of its own.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GridOverlay {
    pub cells: Vec<OverlayCell>,
    pub modified_rows: Vec<u64>,
    pub deleted_rows: Vec<u64>,
    // New rows after the data rows, oldest first.
    pub drafts: Vec<OverlayRow>,
}

// What changed after an edit, so the app updates its buttons without a second call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct PendingSummary {
    pub pending_count: u64,
    pub added_rows: u64,
    pub has_changes: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    // A save may have landed; saving again is refused until the tab is reloaded or the changes discarded.
    pub outcome_unknown: bool,
    pub saving: bool,
    // By row, for the pending bar's breakdown: a deleted row with edits counts once, as a delete.
    pub changes: ChangeSummaryInfo,
}

// One statement of a save, with the values it binds as they would be written, NULL included.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlannedStatement {
    pub sql: String,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SaveGate {
    Run,
    // Safe Mode asks before every write: the statements are shown first.
    Confirm,
    Refuse,
}

// The plan a save would run now, for the confirm sheet and the delete question.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SavePreview {
    pub statements: Vec<PlannedStatement>,
    pub gate: SaveGate,
    // How many rows the save deletes, for the delete question the app asks at every level.
    pub deletes: u64,
    pub is_empty: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RowSaveOutcome {
    Saved { rows: Option<u64> },
    // Nothing was written. `row` is the place of the row the save stopped at, when the engine said.
    RolledBack { error: Box<ErrorInfo>, row: Option<u64> },
    // The save may have landed in part or in full; saving again could write it twice.
    Unknown { error: Box<ErrorInfo>, row: Option<u64> },
}

// Why the tracker refused a save before anything was sent. The app words it.
fn rejection_error(rejection: TrackerRejection) -> CoreError {
    let message = match &rejection {
        TrackerRejection::OutcomeUnknown => "the last save's outcome is unknown; reload or discard first".to_owned(),
        TrackerRejection::AlreadySaving => "these changes are already being saved".to_owned(),
        TrackerRejection::ColumnsNotRead => "the table's columns have not been read yet".to_owned(),
        TrackerRejection::Build(error) => error.to_string(),
        TrackerRejection::ColumnsChanged(columns) => {
            format!("the edits to {} no longer fit the table", columns.join(", "))
        }
        TrackerRejection::KeyChanged => "the table's primary key changed after these edits were made".to_owned(),
    };
    CoreError::failed(rejection.code(), message)
}

// A table tab's rows, or a query result's, as the tracker keys them: by the primary key (ADR 0068). The editor holds
// the pending edits and undo; the app records edits by place, reads the overlay by place, and saves through here.
#[derive(uniffi::Object)]
pub struct TableEditor {
    id: u64,
    session: Arc<Session>,
    tasks: Tasks,
    table: TableRef,
    // The columns a save writes, one per column of the rows; a query result's column that writes none is generated.
    columns: Arc<[ColumnInfo]>,
    identity: RowIdentity,
    lock: Option<EditLock>,
    layout: Layout,
    tracker: Mutex<TabChangeTracker>,
}

enum Layout {
    // A table tab's page holds the catalog's columns first, in the table's order.
    Page,
    // A query result keeps the columns it was read with; each writes the catalog column it traced to (core ADR 0015).
    // Edits name rows of that one result, so rows of another statement can never be keyed against this table.
    Result {
        read: Arc<[ResultColumn]>,
        rows: Weak<ResultStore>,
    },
}

impl TableEditor {
    pub(crate) async fn open(
        session: Arc<Session>,
        tasks: Tasks,
        table: TableName,
        refresh: bool,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<Self>, CoreError> {
        let cancel = token(cancel);
        let runtime = tasks.clone();
        on_runtime(&runtime, async move {
            let table: TableRef = table.into();
            let read = async {
                match refresh {
                    true => session.refresh_columns(table.clone()).await,
                    false => session.columns(table.clone()).await,
                }
            };
            let columns = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(CoreError::Cancelled),
                columns = read => columns?,
            };
            let lock = if session.read_only() {
                Some(EditLock::ReadOnlyConnection)
            } else if !columns.iter().any(|column| column.primary_key) {
                Some(EditLock::NoPrimaryKey)
            } else {
                None
            };
            Ok(Self::build(session, tasks, table, columns, lock, Layout::Page))
        })
        .await
    }

    // `sql` is the statement the result was read with. The table's columns are read again, so a result read after the
    // table changed locks rather than writes a column by its old place.
    pub(crate) async fn open_result(
        session: Arc<Session>,
        tasks: Tasks,
        sql: String,
        rows: Arc<ResultSet>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<Self>, CoreError> {
        let cancel = token(cancel);
        let runtime = tasks.clone();
        on_runtime(&runtime, async move {
            let read = rows.result_columns();
            let held = Arc::downgrade(rows.store());
            let locked = |session, tasks, read: Arc<[ResultColumn]>, lock: EditLock| {
                Self::build(
                    session,
                    tasks,
                    TableRef::new(None, String::new()),
                    Arc::from([]),
                    Some(lock),
                    Layout::Result {
                        read,
                        rows: held.clone(),
                    },
                )
            };
            if session.read_only() {
                return Ok(locked(session, tasks, read, EditLock::ReadOnlyConnection));
            }
            let source = match result_source(&sql, session.grammar(), &read) {
                Ok(source) => source,
                Err(lock) => return Ok(locked(session, tasks, read, lock.into())),
            };
            let catalog = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(CoreError::Cancelled),
                columns = session.refresh_columns(source.table.clone()) => columns?,
            };
            let target = match result_target(&source, &read, &catalog) {
                Ok(target) => target,
                Err(lock) => return Ok(locked(session, tasks, read, lock.into())),
            };
            let columns = read
                .iter()
                .zip(&target.positions)
                .enumerate()
                .map(
                    |(index, (column, position))| match position.and_then(|position| catalog.get(position)) {
                        Some(info) => info.clone(),
                        None => unwritable(index, column),
                    },
                )
                .collect();
            Ok(Self::build(
                session,
                tasks,
                target.table,
                columns,
                None,
                Layout::Result { read, rows: held },
            ))
        })
        .await
    }

    fn build(
        session: Arc<Session>,
        tasks: Tasks,
        table: TableRef,
        columns: Arc<[ColumnInfo]>,
        lock: Option<EditLock>,
        layout: Layout,
    ) -> Arc<Self> {
        let identity = pk_identity(&columns);
        let mut tracker = TabChangeTracker::in_app();
        if lock.is_none() {
            let _ = tracker.set_target(tablepro_core::edits::SaveTarget {
                table: table.clone(),
                columns: columns.to_vec(),
            });
        }
        Arc::new(Self {
            id: NEXT_EDITOR.fetch_add(1, Ordering::Relaxed),
            session,
            tasks,
            table,
            columns,
            identity,
            lock,
            layout,
            tracker: Mutex::new(tracker),
        })
    }

    fn tracker(&self) -> MutexGuard<'_, TabChangeTracker> {
        self.tracker.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn column(&self, column: u32) -> Result<&ColumnInfo, CoreError> {
        usize::try_from(column)
            .ok()
            .and_then(|index| self.columns.get(index))
            .ok_or_else(|| CoreError::failed("edit.out_of_range", format!("no column {column}")))
    }

    fn require_unlocked(&self) -> Result<(), CoreError> {
        match &self.lock {
            None if self.session.read_only() => Err(lock_error(&EditLock::ReadOnlyConnection)),
            None => Ok(()),
            Some(lock) => Err(lock_error(lock)),
        }
    }

    // A page holds the catalog's columns first, which build_page lays out in the catalog's order; a query result is
    // the one the editor was opened on, sorted or not.
    fn check_layout(&self, set: &ResultSet, rows: &[ResultColumn]) -> Result<(), CoreError> {
        let same = match &self.layout {
            Layout::Page => {
                rows.len() >= self.columns.len()
                    && self
                        .columns
                        .iter()
                        .zip(rows)
                        .all(|(catalog, read)| catalog.name == read.name)
            }
            Layout::Result { read, rows: held } => {
                std::ptr::eq(held.as_ptr(), Arc::as_ptr(set.store()))
                    && rows.len() == read.len()
                    && read.iter().zip(rows).all(|(opened, now)| opened.name == now.name)
            }
        };
        match same {
            true => Ok(()),
            false => Err(CoreError::failed(
                "edit.columns_changed",
                "the rows were read with other columns than the table has now",
            )),
        }
    }

    fn key(&self, rows: &ResultSet, read: &[ResultColumn], row: u64) -> Result<Vec<Value>, CoreError> {
        let mut key = Vec::new();
        for (index, column) in self.columns.iter().enumerate().filter(|(_, column)| column.primary_key) {
            let value = self.key_cell(rows, read, row, index, column).ok_or_else(|| {
                CoreError::failed(
                    "edit.key_unreadable",
                    format!(
                        "the key column {} of row {row} cannot be read back exactly",
                        column.name
                    ),
                )
            })?;
            key.push(value);
        }
        Ok(key)
    }

    // The value that names `row` in the key column at `index`. A page reads it beside a cell that can show two values
    // alike, such as a ClickHouse time in the hour a clock change repeats.
    fn key_cell(
        &self,
        rows: &ResultSet,
        read: &[ResultColumn],
        row: u64,
        index: usize,
        column: &ColumnInfo,
    ) -> Option<Value> {
        match exact_key_position(read, self.columns.len(), index) {
            Some(position) => rows.stored_value(row, position).filter(|value| !value.is_null()),
            None => key_value(rows, read, row, index, column),
        }
    }

    // The stable key of a data row, read from its primary key so the edit survives a later sort, filter or page.
    fn row_key(&self, rows: &ResultSet, read: &[ResultColumn], row: u64) -> Result<RowKey, CoreError> {
        let key = self.key(rows, read, row)?;
        RowKey::from_pk_values(&key)
            .ok_or_else(|| CoreError::failed("edit.no_primary_key", "the table has no primary key"))
    }

    fn unreadable_key(&self, rows: &ResultSet, read: &[ResultColumn], row: u64) -> Option<String> {
        self.columns
            .iter()
            .enumerate()
            .filter(|(_, column)| column.primary_key)
            .find(|(index, column)| self.key_cell(rows, read, row, *index, column).is_none())
            .map(|(_, column)| column.name.clone())
    }

    fn check_cell(
        &self,
        dialect: Option<&dyn SqlDialect>,
        column: &ColumnInfo,
        edit: &CellEdit,
        new_row: bool,
        read: Option<&Value>,
    ) -> Result<CellInput, CoreError> {
        let is_bytes_column = matches!(column.column_type.kind, ColumnKind::Bytes { .. });
        if matches!(edit, CellEdit::Bytes { .. }) && !is_bytes_column {
            return Err(parse_error(EditParseError::NotEditable(
                read_only_reason_for(&column.column_type.kind, dialect)
                    .unwrap_or(tablepro_core::edit::ReadOnlyReason::Bytes),
            )));
        }
        let writable_bytes = is_bytes_column
            && matches!(edit, CellEdit::Bytes { .. } | CellEdit::Null | CellEdit::Default)
            && !filled_by_server(column)
            && (new_row || !column.primary_key);
        let open = writable_bytes
            || match new_row {
                true => editable_in_new_row(column, dialect),
                false => editable(column, dialect),
            };
        if !open {
            return Err(parse_error(EditParseError::NotEditable(
                read_only_reason_for(&column.column_type.kind, dialect)
                    .unwrap_or(tablepro_core::edit::ReadOnlyReason::Undecodable),
            )));
        }
        if let CellEdit::Bytes { bytes } = edit {
            check_bytes(column, bytes, dialect)?;
        }
        if !new_row && matches!(edit, CellEdit::Default) && !takes_default(column, dialect) {
            return Err(CoreError::failed(
                "edit.no_default",
                format!("column {} has no default an update can set", column.name),
            ));
        }
        let context = match new_row {
            true => EditContext::InsertDraft,
            false => EditContext::UpdateRow,
        };
        cell_input(column, edit, context, read, dialect).map_err(parse_error)
    }

    // The value the row holds in `column` now, read as the catalog's type where the server text is exact.
    fn stored(&self, rows: &ResultSet, read: &[ResultColumn], row: u64, column: usize) -> Option<Value> {
        let info = self.columns.get(column)?;
        rows.stored_value(row, column)
            .and_then(|value| value_for_column(&value, &read.get(column)?.column_type, &info.column_type))
    }

    // The cells a new draft starts with: the server's value where it fills the column, else what a draft holds.
    fn new_draft(&self) -> Vec<CellInput> {
        self.columns.iter().map(new_draft_cell).collect()
    }

    // A copy of the data row at `row`, or of a new row: its key and the columns the server computes start as a new
    // row's; the rest copy its pending edit or its value, and a value no copy names exactly refuses the whole copy.
    fn duplicate_cells(
        &self,
        rows: &ResultSet,
        read: &[ResultColumn],
        row: Option<u64>,
        key: &RowKey,
    ) -> Result<Vec<CellInput>, CoreError> {
        let dialect = self.session.current_dialect();
        let tracker = self.tracker();
        self.columns
            .iter()
            .enumerate()
            .map(|(index, column)| {
                if column.primary_key || filled_by_server(column) {
                    return Ok(new_draft_cell(column));
                }
                if let Some(input) = tracker.pending_input(key, index) {
                    return Ok(input);
                }
                let Some(row) = row else {
                    return Ok(new_draft_cell(column));
                };
                copied_value(dialect.as_deref(), read, &self.columns, rows, row, index)
                    .map(CellInput::Value)
                    .ok_or_else(|| not_copyable(&column.name, row))
            })
            .collect()
    }

    // Where `key` sits in `rows`, by reading each row's primary key; `None` when it is off this page.
    fn position_of(&self, rows: &ResultSet, read: &[ResultColumn], key: &RowKey) -> Option<u64> {
        if !matches!(key, RowKey::Persisted(_)) {
            return None;
        }
        (0..rows.row_count()).find(|row| self.row_key(rows, read, *row).is_ok_and(|found| &found == key))
    }

    fn summary(&self, tracker: &TabChangeTracker) -> PendingSummary {
        let state = tracker.pending_state();
        PendingSummary {
            pending_count: tracker.pending_count() as u64,
            added_rows: tracker.drafts().len() as u64,
            has_changes: tracker.pending_count() > 0,
            can_undo: tracker.can_undo(),
            can_redo: tracker.can_redo(),
            outcome_unknown: matches!(state, tablepro_core::edits::PendingState::OutcomeUnknown(_)),
            saving: matches!(state, tablepro_core::edits::PendingState::Saving),
            changes: tracker.change_summary().into(),
        }
    }

    // The core outcome to settle on, plus the statement the engine stopped at, so the app can focus its row.
    fn classify(
        &self,
        written: Result<WriteReport, OperationError>,
        resolution: Option<Result<CommitResolution, OperationError>>,
    ) -> (SaveOutcome, Option<CoreError>, Option<usize>) {
        let error = match written {
            Ok(report) => {
                return (
                    SaveOutcome::Committed {
                        rows: report.total_rows(),
                    },
                    None,
                    None,
                );
            }
            Err(error) => error,
        };
        let info = CoreError::from(&error);
        let (outcome, step) = match &error {
            OperationError::Driver(driver) => match driver {
                DriverError::RolledBack { statement_index, .. }
                | DriverError::RowGuardFailed { statement_index, .. }
                | DriverError::GuardUnsupported { statement_index } => {
                    (SaveOutcome::RolledBack, Some(*statement_index))
                }
                DriverError::ReadOnly(_) => (SaveOutcome::RolledBack, None),
                DriverError::CommitOutcomeUnknown { token, .. } => match resolution {
                    Some(Ok(CommitResolution::Applied)) => (SaveOutcome::Committed { rows: None }, None),
                    Some(Ok(CommitResolution::NotApplied)) => (SaveOutcome::RolledBack, None),
                    _ => (
                        SaveOutcome::Unknown(UnknownCause::CommitAckLost { token: token.clone() }),
                        None,
                    ),
                },
                DriverError::PartiallyApplied { statement_index, .. } => (
                    SaveOutcome::Unknown(UnknownCause::PartiallyApplied),
                    Some(*statement_index),
                ),
                other => match other.category() {
                    ErrorCategory::Interrupted | ErrorCategory::Timeout | ErrorCategory::ConnectionLost => {
                        (SaveOutcome::Unknown(UnknownCause::Interrupted), None)
                    }
                    _ => (SaveOutcome::RolledBack, None),
                },
            },
            OperationError::Sql(_) | OperationError::Build(_) | OperationError::Browse(_) => {
                (SaveOutcome::RolledBack, None)
            }
            OperationError::Cancelled => (SaveOutcome::Unknown(UnknownCause::Interrupted), None),
            OperationError::Panicked(_) => (SaveOutcome::Unknown(UnknownCause::Panicked), None),
            OperationError::Closed => (SaveOutcome::Unknown(UnknownCause::Closed), None),
        };
        (outcome, Some(info), step)
    }

    // The grid place of the statement the save stopped at, from the change's source row.
    fn failed_row(
        &self,
        rows: &ResultSet,
        read: &[ResultColumn],
        plan: &SavePlan,
        changes: &TrackedChanges,
        statement_index: Option<usize>,
    ) -> Option<u64> {
        let change = plan.origin(statement_index?)?;
        match changes.source(change)? {
            StatementSource::Insert { draft_id } => {
                let index = draft_ids(&self.tracker()).iter().position(|id| *id == draft_id)?;
                Some(rows.row_count() + index as u64)
            }
            StatementSource::Update { row_key } | StatementSource::Delete { row_key } => {
                self.position_of(rows, read, &row_key)
            }
        }
    }
}

#[uniffi::export]
impl TableEditor {
    // Read again on each call, since a reconnect can make the connection read-only.
    pub fn lock(&self) -> Option<EditLock> {
        match &self.lock {
            None if self.session.read_only() => Some(EditLock::ReadOnlyConnection),
            lock => lock.clone(),
        }
    }

    // Whether a copy of the row holds its values exactly, as `duplicate_rows` refuses one that does not. PostgreSQL's
    // server text for a float, a time or money may not name the stored value (core ADR 0015), and a value the driver
    // could not decode names none, on a table page as in a query result; a pending edit is copied instead.
    pub fn copies_exactly(&self, rows: Arc<ResultSet>, row: u64) -> bool {
        let read = rows.result_columns();
        // A row whose key cannot be read holds no edit, and `duplicate_rows` refuses it for its key.
        let key = self.row_key(&rows, &read, row).ok();
        let dialect = self.session.current_dialect();
        let tracker = self.tracker();
        copies_exactly(dialect.as_deref(), &read, &self.columns, &rows, row, |index| {
            key.as_ref()
                .is_some_and(|key| tracker.pending_input(key, index).is_some())
        })
    }

    // The table a save writes, as the result's driver named it; None while a query result is locked.
    pub fn table(&self) -> Option<TableName> {
        (!self.table.name.is_empty()).then(|| TableName {
            schema: self.table.schema.clone(),
            name: self.table.name.clone(),
        })
    }

    // The page's own locks too: a lock here leaves every row of `rows` as it is.
    pub fn lock_for(&self, rows: Arc<ResultSet>) -> Option<EditLock> {
        if let Some(lock) = self.lock() {
            return Some(lock);
        }
        let read = rows.result_columns();
        if self.check_layout(&rows, &read).is_err() {
            return Some(EditLock::ColumnsChanged);
        }
        if rows.row_count() == 0 {
            return None;
        }
        self.unreadable_key(&rows, &read, 0)
            .map(|column| EditLock::KeyUnreadable { column })
    }

    pub fn columns(&self) -> Vec<EditColumnInfo> {
        let dialect = self.session.current_dialect();
        self.columns
            .iter()
            .enumerate()
            .map(|(index, column)| EditColumnInfo {
                name: match &self.layout {
                    Layout::Result { read, .. } => read.get(index).map_or_else(String::new, |read| read.name.clone()),
                    Layout::Page => column.name.clone(),
                },
                editable: editable(column, dialect.as_deref()),
                editable_in_new_row: editable_in_new_row(column, dialect.as_deref()),
                new_row: match new_draft_cell(column) {
                    CellInput::Value(Value::Null) => CellEdit::Null,
                    _ => CellEdit::Default,
                },
                nullable: column.nullable,
                primary_key: column.primary_key,
                takes_empty: column.column_type.kind.accepts_empty_string(),
                takes_default: takes_default(column, dialect.as_deref()),
                takes_bytes: matches!(column.column_type.kind, ColumnKind::Bytes { .. }) && !filled_by_server(column),
                kind: ValueKind::of_column(&column.column_type.kind),
                labels: match &column.column_type.kind {
                    ColumnKind::Enum { labels, .. } => labels.clone(),
                    _ => Vec::new(),
                },
                multiple: matches!(column.column_type.kind, ColumnKind::Enum { multiple: true, .. }),
                needs_offset: matches!(
                    column.column_type.kind,
                    ColumnKind::Time { with_offset: true, .. }
                        | ColumnKind::Timestamp {
                            zone: TemporalZone::Offset,
                            ..
                        }
                ),
            })
            .collect()
    }

    // The text a cell's editor starts from: the whole value, which the grid shows cut.
    pub fn edit_start(&self, rows: Arc<ResultSet>, row: u64, column: u32) -> Result<EditStart, CoreError> {
        let info = self.column(column)?;
        let dialect = self.session.current_dialect();
        if !editable(info, dialect.as_deref()) {
            return Ok(EditStart::ReadOnly);
        }
        let index = column as usize;
        let kind = rows
            .cell_kind(row, index)
            .ok_or_else(|| CoreError::failed("edit.out_of_range", format!("no cell at row {row}, column {column}")))?;
        // A value the driver could not read, or bytes, have no text that writes them back.
        if matches!(kind, Some(ValueKind::Undecodable | ValueKind::Bytes)) {
            return Ok(EditStart::ReadOnly);
        }
        if matches!(info.column_type.kind, ColumnKind::Array { .. }) {
            let Some(value) = rows.driver_value(row, index) else {
                return Ok(EditStart::ReadOnly);
            };
            return Ok(match edit_text_with(&value, &info.column_type, dialect.as_deref()) {
                EditText::Editable(text) => EditStart::Editable {
                    is_null: value.is_null(),
                    text,
                },
                EditText::ReadOnly(_) => EditStart::ReadOnly,
            });
        }
        let text = rows.full_text(row, index).flatten();
        Ok(EditStart::Editable {
            is_null: text.is_none(),
            text: text.unwrap_or_default(),
        })
    }

    // Reads the text as the save will, so a cell the user leaves can say why it would not save.
    pub fn check(&self, column: u32, edit: CellEdit, new_row: bool) -> Result<(), CoreError> {
        let info = self.column(column)?;
        let dialect = self.session.current_dialect();
        self.check_cell(dialect.as_deref(), info, &edit, new_row, None)
            .map(|_| ())
    }

    pub fn pending(&self) -> PendingSummary {
        let tracker = self.tracker();
        self.summary(&tracker)
    }

    // The pending edits laid over `rows`, by place: the grid draws them without a key of its own.
    pub fn overlay(&self, rows: Arc<ResultSet>) -> GridOverlay {
        let dialect = self.session.current_dialect();
        let tracker = self.tracker();
        let drafts = draft_ids(&tracker)
            .into_iter()
            .filter_map(|id| tracker.draft(id))
            .map(|draft| OverlayRow {
                cells: draft
                    .cells
                    .iter()
                    .enumerate()
                    .map(|(index, input)| pending_cell(input, self.columns.get(index), dialect.as_deref()))
                    .collect(),
            })
            .collect();
        let read = rows.result_columns();
        let mut cells = Vec::new();
        let mut modified_rows = Vec::new();
        let mut deleted_rows = Vec::new();
        // Off-page edits have no place here; a column change locks the page, so it shows no overlay but its drafts.
        if tracker.pending_count() > tracker.drafts().len() && self.check_layout(&rows, &read).is_ok() {
            let width = self.columns.len();
            for row in 0..rows.row_count() {
                let Ok(key) = self.row_key(&rows, &read, row) else {
                    continue;
                };
                if tracker.row_state(&key) == RowState::PendingDelete {
                    deleted_rows.push(row);
                    continue;
                }
                let pending = tracker.pending_inputs(&key, width);
                if pending.is_empty() {
                    continue;
                }
                modified_rows.push(row);
                for (column, input) in pending {
                    cells.push(OverlayCell {
                        row,
                        column: column as u32,
                        cell: pending_cell(input, self.columns.get(column), dialect.as_deref()),
                    });
                }
            }
        }
        GridOverlay {
            cells,
            modified_rows,
            deleted_rows,
            drafts,
        }
    }

    // A pending binary value's first `max_bytes` and its whole length, by the cell's place as in `overlay`; `None` for a
    // cell with no pending value, or one of another kind.
    pub fn pending_bytes(
        &self,
        rows: Arc<ResultSet>,
        row: u64,
        column: u32,
        max_bytes: u64,
    ) -> Result<Option<CellBytes>, CoreError> {
        self.column(column)?;
        let data_rows = rows.row_count();
        let tracker = self.tracker();
        let key = if row < data_rows {
            let read = rows.result_columns();
            self.check_layout(&rows, &read)?;
            self.row_key(&rows, &read, row)?
        } else {
            match draft_at(&draft_ids(&tracker), row - data_rows) {
                Some(id) => RowKey::Draft(id),
                None => return Ok(None),
            }
        };
        let Some(CellInput::Value(Value::Bytes(bytes))) = tracker.held_input(&key, column as usize) else {
            return Ok(None);
        };
        let end = usize::try_from(max_bytes).unwrap_or(usize::MAX).min(bytes.len());
        Ok(Some(CellBytes {
            bytes: bytes[..end].to_vec(),
            length: bytes.len() as u64,
        }))
    }

    // Records a cell the user committed. A data row is named by its primary key; a new row by its place after the data.
    pub fn set_cell(
        &self,
        rows: Arc<ResultSet>,
        row: u64,
        column: u32,
        edit: CellEdit,
    ) -> Result<PendingSummary, CoreError> {
        self.require_unlocked()?;
        let info = self.column(column)?;
        let index = column as usize;
        let read = rows.result_columns();
        let data_rows = rows.row_count();
        let dialect = self.session.current_dialect();
        let tracker_edit = if row < data_rows {
            self.check_layout(&rows, &read)?;
            let original = self.stored(&rows, &read, row, index);
            let typed = typed_read(&rows, row, index).or_else(|| original.clone());
            let original = original
                .unwrap_or_else(|| unread_original(dialect.as_deref(), &read, &self.columns, &rows, row, index));
            // Typing an array back as it was is no edit.
            let typed = match info.column_type.kind {
                ColumnKind::Array { .. } => Some(original.clone()),
                _ => typed,
            };
            let value = self.check_cell(dialect.as_deref(), info, &edit, false, typed.as_ref())?;
            let row_key = self.row_key(&rows, &read, row)?;
            TrackerEdit::Cell {
                row_key,
                col: index,
                original,
                value,
            }
        } else {
            let draft_id = draft_at(&draft_ids(&self.tracker()), row - data_rows)
                .ok_or_else(|| CoreError::failed("edit.out_of_range", format!("no new row at {row}")))?;
            let input = match copied_back(dialect.as_deref(), info, &edit) {
                Some(input) => input,
                None => self.check_cell(dialect.as_deref(), info, &edit, true, None)?,
            };
            TrackerEdit::DraftCell {
                draft_id,
                col: index,
                input,
            }
        };
        let mut tracker = self.tracker();
        let _ = tracker.apply(tracker_edit);
        Ok(self.summary(&tracker))
    }

    // A new row after the data rows, holding the server's value where it fills the column, else NULL.
    pub fn insert_row(&self) -> Result<PendingSummary, CoreError> {
        self.require_unlocked()?;
        let cells = self.new_draft();
        let mut tracker = self.tracker();
        let _ = tracker.apply(TrackerEdit::InsertDrafts { rows: vec![cells] });
        Ok(self.summary(&tracker))
    }

    // Each row copied once, in the order given; a data row copies only where its value reads back exactly.
    pub fn duplicate_rows(&self, rows: Arc<ResultSet>, places: Vec<u64>) -> Result<PendingSummary, CoreError> {
        self.require_unlocked()?;
        let read = rows.result_columns();
        let data_rows = rows.row_count();
        let order = draft_ids(&self.tracker());
        let mut drafts = Vec::new();
        for place in places {
            let (row, key) = if place < data_rows {
                self.check_layout(&rows, &read)?;
                (Some(place), self.row_key(&rows, &read, place)?)
            } else {
                match draft_at(&order, place - data_rows) {
                    Some(id) => (None, RowKey::Draft(id)),
                    None => continue,
                }
            };
            drafts.push(self.duplicate_cells(&rows, &read, row, &key)?);
        }
        let mut tracker = self.tracker();
        let _ = tracker.apply(TrackerEdit::InsertDrafts { rows: drafts });
        Ok(self.summary(&tracker))
    }

    // A new row is dropped; a data row is marked for the save to delete, with its edits.
    pub fn delete_rows(&self, rows: Arc<ResultSet>, places: Vec<u64>) -> Result<PendingSummary, CoreError> {
        self.require_unlocked()?;
        let read = rows.result_columns();
        let data_rows = rows.row_count();
        let order = draft_ids(&self.tracker());
        let mut persisted = Vec::new();
        let mut drafts = Vec::new();
        let mut checked = false;
        for place in places {
            if place < data_rows {
                if !checked {
                    self.check_layout(&rows, &read)?;
                    checked = true;
                }
                let key = self.row_key(&rows, &read, place)?;
                let original = (0..self.columns.len())
                    .map(|index| rows.stored_value(place, index).unwrap_or(Value::Null))
                    .collect::<Vec<_>>();
                persisted.push((key, Arc::from(original)));
            } else if let Some(id) = draft_at(&order, place - data_rows) {
                drafts.push(id);
            }
        }
        let mut tracker = self.tracker();
        let _ = tracker.apply(TrackerEdit::DeleteRows { persisted, drafts });
        Ok(self.summary(&tracker))
    }

    // Un-delete data rows marked for deletion.
    pub fn restore_rows(&self, rows: Arc<ResultSet>, places: Vec<u64>) -> Result<PendingSummary, CoreError> {
        self.require_unlocked()?;
        let read = rows.result_columns();
        let data_rows = rows.row_count();
        let mut keys = Vec::new();
        for place in places.into_iter().filter(|place| *place < data_rows) {
            if let Ok(key) = self.row_key(&rows, &read, place) {
                keys.push(key);
            }
        }
        let mut tracker = self.tracker();
        let _ = tracker.restore_rows(keys);
        Ok(self.summary(&tracker))
    }

    pub fn undo(&self) -> PendingSummary {
        let mut tracker = self.tracker();
        let _ = tracker.undo();
        self.summary(&tracker)
    }

    pub fn redo(&self) -> PendingSummary {
        let mut tracker = self.tracker();
        let _ = tracker.redo();
        self.summary(&tracker)
    }

    pub fn discard(&self) -> PendingSummary {
        let mut tracker = self.tracker();
        let _ = tracker.discard();
        self.summary(&tracker)
    }

    // The statements the save would run now, the Safe Mode gate and how many rows it deletes.
    pub fn preview(&self) -> Result<SavePreview, CoreError> {
        self.require_unlocked()?;
        let dialect = self
            .session
            .current_dialect()
            .ok_or_else(|| CoreError::failed("ffi.not_connected", "the session has no connection"))?;
        let gate = save_gate(self.session.safe_mode());
        let tracker = self.tracker();
        let Some((_, changes)) = tracker.preview_save().map_err(rejection_error)? else {
            return Ok(SavePreview {
                statements: Vec::new(),
                gate,
                deletes: 0,
                is_empty: true,
            });
        };
        let deletes = changes
            .changes
            .changes
            .iter()
            .filter(|change| matches!(change, tablepro_core::save::RowChange::Delete { .. }))
            .count() as u64;
        let plan =
            plan_save(&*dialect, &self.table, &self.columns, &self.identity, &changes.changes).map_err(build_error)?;
        let statements = plan.batch.steps.iter().map(|step| planned(&step.statement)).collect();
        Ok(SavePreview {
            statements,
            gate,
            deletes,
            is_empty: plan.batch.steps.is_empty(),
        })
    }

    // Saves the pending changes. `confirmed` answers Safe Mode's question; the tracker settles on the outcome, so a
    // commit drops the saved rows, a rollback keeps them, and an unknown outcome refuses the next save.
    pub async fn save(
        &self,
        rows: Arc<ResultSet>,
        confirmed: bool,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<RowSaveOutcome, CoreError> {
        self.require_unlocked()?;
        let planned_gate = save_gate(self.session.safe_mode());
        if planned_gate == SaveGate::Refuse {
            return Err(lock_error(&EditLock::ReadOnlyConnection));
        }
        if planned_gate == SaveGate::Confirm && !confirmed {
            return Err(CoreError::failed(
                "edit.not_confirmed",
                "Safe Mode asks before this save and it was not answered",
            ));
        }
        let dialect = self
            .session
            .current_dialect()
            .ok_or_else(|| CoreError::failed("ffi.not_connected", "the session has no connection"))?;
        let batch = match self.tracker().begin_save() {
            Ok(Some(batch)) => batch,
            Ok(None) => return Ok(RowSaveOutcome::Saved { rows: Some(0) }),
            Err(rejection) => return Err(rejection_error(rejection)),
        };
        let plan = match plan_save(
            &*dialect,
            &batch.table,
            &batch.columns,
            &self.identity,
            &batch.changes.changes,
        ) {
            Ok(plan) => plan,
            Err(error) => {
                // Nothing was sent, so the changes stay as they were.
                let _ = self.tracker().settle_save(&SaveOutcome::RolledBack, batch.snapshot);
                return Err(build_error(error));
            }
        };
        let run = self
            .run_batch(
                &plan,
                &batch.table,
                &batch.columns,
                &batch.changes.changes,
                planned_gate,
                cancel,
            )
            .await;
        let (written, resolution) = match run {
            Ok(pair) => pair,
            Err(refused) => {
                let _ = self.tracker().settle_save(&SaveOutcome::RolledBack, batch.snapshot);
                return Err(refused);
            }
        };
        Ok(self.finish_save(&rows, written, resolution, &plan, &batch.changes, batch.snapshot))
    }
}

// New rows in the order they were made, a batch in its own: the tracker keeps them bottom up for a grid that shows the
// newest on top, and this one shows them after the data rows, the oldest first (core ADR 0093).
fn draft_ids(tracker: &TabChangeTracker) -> Vec<u64> {
    let mut ids: Vec<u64> = tracker.drafts().keys().copied().collect();
    ids.sort_unstable();
    ids
}

// The new row at `index` after the data rows, in the order `draft_ids` gives.
fn draft_at(order: &[u64], index: u64) -> Option<u64> {
    order.get(usize::try_from(index).ok()?).copied()
}

fn lock_error(lock: &EditLock) -> CoreError {
    match lock {
        EditLock::ReadOnlyConnection => CoreError::failed("edit.read_only_connection", "the connection is read-only"),
        EditLock::NoPrimaryKey => CoreError::failed("edit.no_primary_key", "the table has no primary key"),
        EditLock::KeyUnreadable { column } => CoreError::failed(
            "edit.key_unreadable",
            format!("the key column {column} cannot be read back exactly"),
        ),
        EditLock::ColumnsChanged => CoreError::failed(
            "edit.columns_changed",
            "the rows were read with other columns than the table has now",
        ),
        EditLock::NotOneSelect => CoreError::failed("edit.not_one_select", "only the rows of one SELECT can be edited"),
        EditLock::MoreThanOneTable => CoreError::failed(
            "edit.more_than_one_table",
            "rows from more than one table, a subquery or a CTE cannot be edited",
        ),
        EditLock::Collapsed => {
            CoreError::failed("edit.collapsed", "grouped, distinct or computed rows cannot be edited")
        }
        EditLock::Untraced => CoreError::failed("edit.untraced", "only rows read straight from a table can be edited"),
        EditLock::KeyNotShown => CoreError::failed(
            "edit.key_not_shown",
            "the result leaves out part of the table's primary key",
        ),
    }
}

fn parse_error(error: EditParseError) -> CoreError {
    CoreError::failed(error.code(), error.to_string())
}

fn build_error(error: tablepro_core::dml::BuildSqlError) -> CoreError {
    CoreError::failed(error.code(), error.to_string())
}
