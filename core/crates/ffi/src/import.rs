use std::io::Read;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tablepro_core::dialect::SqlDialect;
use tablepro_core::edit::CellInput;
use tablepro_core::export::CsvDelimiter;
use tablepro_core::import::{
    CsvImportOptions, CsvRowError, ImportColumn, ImportError, JsonCell, JsonImportError, JsonImportFormat,
    MAX_CSV_FILE_BYTES, MAX_PREVIEW_ROWS, json_row_to_cells, plan_import, read_csv, read_json, row_to_cells,
    suggest_mapping,
};
use tablepro_core::meta::TableRef;
use tablepro_core::{CallOptions, DriverError, ErrorCategory, WriteBatch, WriteKind};
use tablepro_session::runtime::Tasks;
use tablepro_session::{OperationError, OperationKind, Session};

use crate::cancel_token::{CancelToken, token};
use crate::catalog::TableName;
use crate::error::{CoreError, ErrorInfo};
use crate::row_edits::{SaveGate, save_gate};
use crate::runtime::on_runtime;
use crate::session::DatabaseSession;

// As the Linux import allows: each statement gets this much on top of the call's own deadline.
const TIME_PER_STATEMENT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CsvDelimiterTag {
    Comma,
    Semicolon,
    Tab,
    Pipe,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CsvReadOptions {
    pub delimiter: CsvDelimiterTag,
    // The first record names the fields.
    pub has_header: bool,
    // A field holding exactly this reads as NULL. Empty by default, as every export writes NULL.
    pub null_text: String,
}

// Headers are empty strings when the file has none, one per field of the widest row.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CsvPreview {
    pub headers: Vec<String>,
    // As long as the file wrote each: the import leaves a field a short row lacks to the column's default.
    pub rows: Vec<Vec<String>>,
    // More rows follow the ones shown; the import reads them all.
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum JsonImportFormatTag {
    Array,
    Lines,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum JsonCellPreview {
    Missing,
    Null,
    Text { value: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct JsonPreview {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<JsonCellPreview>>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportColumnInfo {
    pub name: String,
    pub type_name: String,
    pub nullable: bool,
    pub has_default: bool,
    // A generated column or an identity that refuses a value: no field is ever mapped to it.
    pub server_filled: bool,
    // An empty field is an empty value here rather than NULL, when the NULL text is empty.
    pub takes_empty: bool,
}

// A field the column's type cannot read. `line` counts the header as line 1, as a spreadsheet shows it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CsvRowFault {
    pub line: u64,
    pub column: String,
    pub text: String,
    // The edit parse error's code, as a cell edit refused for the same reason has.
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CsvImportCheck {
    // `statements` are the SQL texts the rows write as, in order; Safe Mode shows them before a confirmed run.
    // `plan` names this plan to `run`, so a plan replaced since is never the one written.
    Ready {
        plan: u64,
        rows: u64,
        statements: Vec<String>,
        gate: SaveGate,
    },
    // The file has no rows past its header.
    Empty,
    RowRefused {
        fault: CsvRowFault,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CsvImportOutcome {
    Imported {
        rows: u64,
    },
    // Nothing was written. The lines are those of the statement that failed, when the engine said which.
    RolledBack {
        error: Box<ErrorInfo>,
        lines: Option<LineSpan>,
    },
    // Stopped, cut off, or written in part where the engine has no transaction to undo it: the table may hold some
    // rows or none. The lines are those of the statement that failed, when the engine said which.
    Unknown {
        error: Box<ErrorInfo>,
        lines: Option<LineSpan>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct LineSpan {
    pub first: u64,
    pub last: u64,
}

// A table's columns as a CSV import writes them, and the import planned last.
#[derive(uniffi::Object)]
pub struct CsvImport {
    session: Arc<Session>,
    tasks: Tasks,
    table: TableRef,
    columns: Arc<[ImportColumn]>,
    plans: Mutex<Plans>,
}

// A table's columns as a JSON or JSON Lines import writes them, and the import planned last.
#[derive(uniffi::Object)]
pub struct JsonImport {
    session: Arc<Session>,
    tasks: Tasks,
    table: TableRef,
    columns: Arc<[ImportColumn]>,
    plans: Mutex<Plans>,
}

// The last plan begun and the one ready to run, changed together so a slower plan never replaces a later one.
#[derive(Default)]
struct Plans {
    last: u64,
    ready: Option<Planned>,
}

struct Planned {
    id: u64,
    batch: Arc<WriteBatch>,
    step_rows: Vec<Range<usize>>,
    first_line: usize,
    // Exact 1-based line numbers per row when non-contiguous (e.g. JSON Lines skipping blank lines).
    row_lines: Option<Vec<usize>>,
    rows: usize,
    gate: SaveGate,
}

#[uniffi::export]
impl DatabaseSession {
    // The table's columns as the server defines them now.
    pub async fn open_csv_import(
        &self,
        table: TableName,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<CsvImport>, CoreError> {
        let (session, tasks, table, columns) = open_import_target(self, table, cancel).await?;
        Ok(Arc::new(CsvImport {
            session,
            tasks,
            table,
            columns,
            plans: Mutex::new(Plans::default()),
        }))
    }

    // The table's columns as the server defines them now, for a JSON or JSON Lines import.
    pub async fn open_json_import(
        &self,
        table: TableName,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<JsonImport>, CoreError> {
        let (session, tasks, table, columns) = open_import_target(self, table, cancel).await?;
        Ok(Arc::new(JsonImport {
            session,
            tasks,
            table,
            columns,
            plans: Mutex::new(Plans::default()),
        }))
    }
}

async fn open_import_target(
    db: &DatabaseSession,
    table: TableName,
    cancel: Option<Arc<CancelToken>>,
) -> Result<(Arc<Session>, Tasks, TableRef, Arc<[ImportColumn]>), CoreError> {
    let session = db.session().clone();
    let tasks = db.tasks().clone();
    let cancel = token(cancel);
    on_runtime(db.tasks(), async move {
        let table: TableRef = table.into();
        let definition = session
            .run_cancellable(OperationKind::Metadata, &cancel, |lease, options| {
                let table = table.clone();
                async move { Ok(lease.fetch_table_definition(&table, options).await?) }
            })
            .await?;
        let columns: Arc<[ImportColumn]> = definition.columns.iter().map(ImportColumn::from_definition).collect();
        if columns.is_empty() {
            return Err(CoreError::failed("import.no_table_columns", "the table has no columns"));
        }
        Ok((session, tasks, table, columns))
    })
    .await
}

#[uniffi::export]
impl CsvImport {
    pub fn columns(&self) -> Vec<ImportColumnInfo> {
        import_column_infos(&self.columns)
    }

    // The first rows, enough to judge the delimiter and the header.
    pub async fn preview(&self, path: String, options: CsvReadOptions) -> Result<CsvPreview, CoreError> {
        let options = CsvImportOptions::from(options);
        blocking(&self.tasks, move || {
            let bytes = read_file(&path)?;
            let sheet = read_csv(&bytes, &options, Some(MAX_PREVIEW_ROWS)).map_err(read_error)?;
            Ok(CsvPreview {
                headers: sheet.headers,
                rows: sheet.rows,
                truncated: sheet.truncated,
            })
        })
        .await
    }

    // Per column, the field whose header names it, ignoring case and surrounding space; never a server-filled one.
    pub fn suggest_mapping(&self, headers: Vec<String>) -> Vec<Option<u32>> {
        suggest_column_mapping(&headers, &self.columns)
    }

    // Reads the whole file and plans its rows into the table, `mapping` naming a field per column (None leaves the
    // column to its default). The plan replaces any planned before and is what `run` writes.
    pub async fn plan(
        &self,
        path: String,
        options: CsvReadOptions,
        mapping: Vec<Option<u32>>,
    ) -> Result<CsvImportCheck, CoreError> {
        validate_mapping_len(&mapping, self.columns.len())?;
        let id = begin_plan(&self.plans);
        let dialect = current_dialect(&self.session)?;
        let gate = save_gate(self.session.safe_mode());
        let columns = self.columns.clone();
        let table = self.table.clone();
        let options = CsvImportOptions::from(options);
        let planned = blocking(&self.tasks, move || {
            plan_file(id, &path, &options, &mapping, &columns, &table, &*dialect, gate)
        })
        .await?;
        finish_plan(&self.plans, id, planned)
    }

    // Writes the plan `plan` names, once, while it is the last one made. `confirmed` says the user answered Safe Mode's
    // question; a level saved since the plan refuses before anything is sent.
    pub async fn run(
        &self,
        plan: u64,
        confirmed: bool,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<CsvImportOutcome, CoreError> {
        run_plan(&self.session, &self.tasks, &self.plans, plan, confirmed, cancel).await
    }
}

#[uniffi::export]
impl JsonImport {
    pub fn columns(&self) -> Vec<ImportColumnInfo> {
        import_column_infos(&self.columns)
    }

    // The first records, keeping absent keys, JSON null, and scalar/nested text distinct.
    pub async fn preview(&self, path: String, format: JsonImportFormatTag) -> Result<JsonPreview, CoreError> {
        let format = JsonImportFormat::from(format);
        blocking(&self.tasks, move || {
            let bytes = read_file(&path)?;
            let sheet = read_json(&bytes, format, Some(MAX_PREVIEW_ROWS)).map_err(json_read_error)?;
            Ok(JsonPreview {
                headers: sheet.headers,
                rows: sheet
                    .rows
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .map(|cell| match cell {
                                JsonCell::Missing => JsonCellPreview::Missing,
                                JsonCell::Null => JsonCellPreview::Null,
                                JsonCell::String(value) | JsonCell::Text(value) => JsonCellPreview::Text { value },
                            })
                            .collect()
                    })
                    .collect(),
                truncated: sheet.truncated,
            })
        })
        .await
    }

    // Per column, the key whose name matches it, ignoring case and surrounding space; never a server-filled one.
    pub fn suggest_mapping(&self, headers: Vec<String>) -> Vec<Option<u32>> {
        suggest_column_mapping(&headers, &self.columns)
    }

    // Reads the whole file and plans its objects into the table. The plan replaces any planned before and is what
    // `run` writes.
    pub async fn plan(
        &self,
        path: String,
        format: JsonImportFormatTag,
        mapping: Vec<Option<u32>>,
    ) -> Result<CsvImportCheck, CoreError> {
        validate_mapping_len(&mapping, self.columns.len())?;
        let id = begin_plan(&self.plans);
        let dialect = current_dialect(&self.session)?;
        let gate = save_gate(self.session.safe_mode());
        let columns = self.columns.clone();
        let table = self.table.clone();
        let format = JsonImportFormat::from(format);
        let planned = blocking(&self.tasks, move || {
            plan_json_file(id, &path, format, &mapping, &columns, &table, &*dialect, gate)
        })
        .await?;
        finish_plan(&self.plans, id, planned)
    }

    // Writes the plan `plan` names, once, while it is the last one made.
    pub async fn run(
        &self,
        plan: u64,
        confirmed: bool,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<CsvImportOutcome, CoreError> {
        run_plan(&self.session, &self.tasks, &self.plans, plan, confirmed, cancel).await
    }
}

fn lock_plans(plans: &Mutex<Plans>) -> std::sync::MutexGuard<'_, Plans> {
    plans.lock().unwrap_or_else(PoisonError::into_inner)
}

fn import_column_infos(columns: &[ImportColumn]) -> Vec<ImportColumnInfo> {
    columns
        .iter()
        .map(|column| ImportColumnInfo {
            name: column.info.name.clone(),
            type_name: column.info.column_type.name.clone(),
            nullable: column.info.nullable,
            has_default: !column.info.default.is_none(),
            server_filled: column.server_filled,
            takes_empty: column.info.column_type.kind.accepts_empty_string(),
        })
        .collect()
}

fn suggest_column_mapping(headers: &[String], columns: &[ImportColumn]) -> Vec<Option<u32>> {
    suggest_mapping(headers, columns)
        .into_iter()
        .map(|field| field.and_then(|field| u32::try_from(field).ok()))
        .collect()
}

fn validate_mapping_len(mapping: &[Option<u32>], column_count: usize) -> Result<(), CoreError> {
    if mapping.len() != column_count {
        return Err(CoreError::failed(
            "import.mapping_invalid",
            format!("{} fields mapped for {column_count} columns", mapping.len()),
        ));
    }
    Ok(())
}

fn begin_plan(plans: &Mutex<Plans>) -> u64 {
    let mut plans = lock_plans(plans);
    plans.last = plans.last.wrapping_add(1);
    plans.ready = None;
    plans.last
}

fn current_dialect(session: &Session) -> Result<Arc<dyn SqlDialect>, CoreError> {
    session
        .current_dialect()
        .ok_or_else(|| CoreError::failed("ffi.not_connected", "the session has no connection"))
}

fn finish_plan(
    plans: &Mutex<Plans>,
    id: u64,
    planned: Result<Option<Planned>, CsvRowFault>,
) -> Result<CsvImportCheck, CoreError> {
    let check = match &planned {
        Ok(Some(planned)) => CsvImportCheck::Ready {
            plan: planned.id,
            rows: u64::try_from(planned.rows).unwrap_or(u64::MAX),
            statements: planned
                .batch
                .steps
                .iter()
                .map(|step| step.statement.sql().to_owned())
                .collect(),
            gate: planned.gate,
        },
        Ok(None) => CsvImportCheck::Empty,
        Err(fault) => CsvImportCheck::RowRefused { fault: fault.clone() },
    };
    if let Ok(Some(planned)) = planned {
        // A plan that finishes after a later one began is dropped, whatever order they end in.
        let mut plans = lock_plans(plans);
        if plans.last != id {
            return Err(CoreError::failed(
                "import.plan_replaced",
                "a later plan replaced this one",
            ));
        }
        plans.ready = Some(planned);
    }
    Ok(check)
}

async fn run_plan(
    session: &Arc<Session>,
    tasks: &Tasks,
    plans: &Mutex<Plans>,
    plan: u64,
    confirmed: bool,
    cancel: Option<Arc<CancelToken>>,
) -> Result<CsvImportOutcome, CoreError> {
    // Checked before the plan is taken, so a refusal leaves it to run once answered.
    let planned = {
        let mut plans = lock_plans(plans);
        let Some(planned) = plans.ready.as_ref().filter(|planned| planned.id == plan) else {
            return Err(CoreError::failed("import.not_planned", "no import is planned"));
        };
        if planned.gate == SaveGate::Confirm && !confirmed {
            return Err(CoreError::failed(
                "import.not_confirmed",
                "Safe Mode asks before this import and it was not answered",
            ));
        }
        match save_gate(session.safe_mode()) {
            SaveGate::Refuse => {
                return Err(CoreError::failed(
                    "edit.read_only_connection",
                    "the connection is read-only",
                ));
            }
            now if now != planned.gate => return Err(safe_mode_changed()),
            _ => {}
        }
        plans.ready.take()
    };
    let Some(planned) = planned else {
        return Err(CoreError::failed("import.not_planned", "no import is planned"));
    };
    let session = session.clone();
    let cancel = token(cancel);
    on_runtime(tasks, async move {
        let gated = session.clone();
        let batch = planned.batch.clone();
        let gate = planned.gate;
        let written = session
            .run_cancellable(
                OperationKind::Save(WriteKind::RowChanges),
                &cancel,
                move |lease, options| {
                    let (batch, gated) = (batch.clone(), gated.clone());
                    async move {
                        // Checked again on the lease, so a level saved while the import waited for it holds.
                        if save_gate(gated.safe_mode()) != gate {
                            return Ok(Err(safe_mode_changed()));
                        }
                        let options = with_time_for(options, batch.steps.len());
                        Ok(Ok(lease.write_batch(&batch, options).await?))
                    }
                },
            )
            .await;
        match written {
            Ok(Err(refused)) => Err(refused),
            Ok(Ok(_)) => Ok(CsvImportOutcome::Imported {
                rows: u64::try_from(planned.rows).unwrap_or(u64::MAX),
            }),
            Err(error) => Ok(failed(&error, &planned)),
        }
    })
    .await
}

#[expect(
    clippy::too_many_arguments,
    reason = "one call, from plan, with what it read from the import"
)]
fn plan_file(
    id: u64,
    path: &str,
    options: &CsvImportOptions,
    mapping: &[Option<u32>],
    columns: &[ImportColumn],
    table: &TableRef,
    dialect: &dyn SqlDialect,
    gate: SaveGate,
) -> Result<Result<Option<Planned>, CsvRowFault>, CoreError> {
    let bytes = read_file(path)?;
    let sheet = read_csv(&bytes, options, None).map_err(read_error)?;
    drop(bytes);
    let width = sheet.width();
    let mapping: Vec<Option<usize>> = mapping
        .iter()
        .map(|field| field.and_then(|field| usize::try_from(field).ok()))
        .collect();
    if let Some(field) = mapping.iter().flatten().find(|field| **field >= width) {
        return Err(CoreError::failed(
            "import.mapping_invalid",
            format!("field {field} is past the file's {width} fields"),
        ));
    }
    if sheet.rows.is_empty() {
        return Ok(Ok(None));
    }
    let first_line = if options.has_header { 2 } else { 1 };
    let mut rows: Vec<Vec<CellInput>> = Vec::with_capacity(sheet.rows.len());
    for (index, row) in sheet.rows.into_iter().enumerate() {
        match row_to_cells(&row, &mapping, columns, options, first_line + index, dialect) {
            Ok(cells) => rows.push(cells),
            Err(error) => return Ok(Err(CsvRowFault::from(error))),
        }
    }
    let count = rows.len();
    let plan = plan_import(dialect, table, columns, rows)
        .map_err(|error| CoreError::failed(error.code(), error.to_string()))?;
    Ok(Ok(Some(Planned {
        id,
        batch: Arc::new(plan.batch),
        step_rows: plan.step_rows,
        first_line,
        row_lines: None,
        rows: count,
        gate,
    })))
}

#[expect(
    clippy::too_many_arguments,
    reason = "one call, from plan, with what it read from the import"
)]
fn plan_json_file(
    id: u64,
    path: &str,
    format: JsonImportFormat,
    mapping: &[Option<u32>],
    columns: &[ImportColumn],
    table: &TableRef,
    dialect: &dyn SqlDialect,
    gate: SaveGate,
) -> Result<Result<Option<Planned>, CsvRowFault>, CoreError> {
    let bytes = read_file(path)?;
    let sheet = read_json(&bytes, format, None).map_err(json_read_error)?;
    drop(bytes);
    if sheet.rows.is_empty() {
        return Ok(Ok(None));
    }
    let width = sheet.headers.len();
    let mapping: Vec<Option<usize>> = mapping
        .iter()
        .map(|field| field.and_then(|field| usize::try_from(field).ok()))
        .collect();
    if let Some(field) = mapping.iter().flatten().find(|field| **field >= width) {
        return Err(CoreError::failed(
            "import.mapping_invalid",
            format!("field {field} is past the file's {width} fields"),
        ));
    }
    let mut rows: Vec<Vec<CellInput>> = Vec::with_capacity(sheet.rows.len());
    for (index, row) in sheet.rows.into_iter().enumerate() {
        let row_line = sheet.lines.get(index).copied().unwrap_or(index + 1);
        match json_row_to_cells(&row, &mapping, columns, row_line, dialect) {
            Ok(cells) => rows.push(cells),
            Err(error) => return Ok(Err(CsvRowFault::from(error))),
        }
    }
    let count = rows.len();
    let plan = plan_import(dialect, table, columns, rows)
        .map_err(|error| CoreError::failed(error.code(), error.to_string()))?;
    Ok(Ok(Some(Planned {
        id,
        batch: Arc::new(plan.batch),
        step_rows: plan.step_rows,
        first_line: 1,
        row_lines: Some(sheet.lines),
        rows: count,
        gate,
    })))
}

fn read_file(path: &str) -> Result<Vec<u8>, CoreError> {
    let path = PathBuf::from(path);
    let unreadable = |error: std::io::Error| {
        let mut failed = CoreError::failed("import.unreadable", format!("{}: {error}", path.display()));
        if let CoreError::Failed { info } = &mut failed {
            info.path = Some(path.display().to_string());
        }
        failed
    };
    let file = std::fs::File::open(&path).map_err(&unreadable)?;
    // Every row becomes part of one write held in memory, so a file past the cap is refused, not read whole.
    let cap = u64::try_from(MAX_CSV_FILE_BYTES).unwrap_or(u64::MAX);
    let mut bytes = Vec::new();
    file.take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(&unreadable)?;
    if bytes.len() > MAX_CSV_FILE_BYTES {
        return Err(CoreError::failed(
            "import.too_large",
            format!("the file is past the {MAX_CSV_FILE_BYTES} bytes an import reads"),
        ));
    }
    Ok(bytes)
}

fn read_error(error: ImportError) -> CoreError {
    let code = match &error {
        ImportError::NotUtf8 { .. } => "import.not_utf8",
        ImportError::Malformed { .. } => "import.malformed",
        ImportError::NoColumns => "import.no_columns",
        ImportError::TooManyFields { .. } => "import.too_many_fields",
    };
    CoreError::failed(code, error.to_string())
}

fn json_read_error(error: JsonImportError) -> CoreError {
    let code = match &error {
        JsonImportError::NotUtf8 { .. } => "import.not_utf8",
        JsonImportError::Malformed { .. } => "import.json_malformed",
        JsonImportError::ExpectedArray => "import.json_expected_array",
        JsonImportError::ExpectedObject { .. } => "import.json_expected_object",
        JsonImportError::NoColumns => "import.no_columns",
        JsonImportError::TooManyFields { .. } => "import.json_too_many_fields",
    };
    CoreError::failed(code, error.to_string())
}

fn with_time_for(options: CallOptions, statements: usize) -> CallOptions {
    let extra = TIME_PER_STATEMENT.saturating_mul(u32::try_from(statements).unwrap_or(u32::MAX));
    CallOptions::new(
        options.deadline().map(|deadline| deadline + extra),
        options.cancel().clone(),
    )
}

fn safe_mode_changed() -> CoreError {
    CoreError::failed(
        "import.safe_mode_changed",
        "the connection's Safe Mode changed after the import was planned",
    )
}

// As the Linux import words a failure: by the lines of the file the failed statement held.
fn failed(error: &OperationError, planned: &Planned) -> CsvImportOutcome {
    let info = || CoreError::from(error).into_info();
    let lines = |step: usize| {
        planned.step_rows.get(step).map(|rows| {
            if let Some(row_lines) = &planned.row_lines {
                let first = row_lines.get(rows.start).copied().unwrap_or(rows.start + 1);
                let last_idx = rows.end.saturating_sub(1);
                let last = row_lines.get(last_idx).copied().unwrap_or(last_idx + 1);
                LineSpan {
                    first: line(first),
                    last: line(last),
                }
            } else {
                LineSpan {
                    first: line(planned.first_line + rows.start),
                    last: line(planned.first_line + rows.end.saturating_sub(1)),
                }
            }
        })
    };
    match error {
        OperationError::Driver(driver) => match driver {
            DriverError::RolledBack { statement_index, .. }
            | DriverError::RowGuardFailed { statement_index, .. }
            | DriverError::GuardUnsupported { statement_index } => CsvImportOutcome::RolledBack {
                error: info(),
                lines: lines(*statement_index),
            },
            // As a row save reads it: what landed before the failed statement is not known to have stayed.
            DriverError::PartiallyApplied { statement_index, .. } => CsvImportOutcome::Unknown {
                error: info(),
                lines: lines(*statement_index),
            },
            DriverError::ReadOnly(_) => CsvImportOutcome::RolledBack {
                error: info(),
                lines: None,
            },
            DriverError::CommitOutcomeUnknown { .. } => CsvImportOutcome::Unknown {
                error: info(),
                lines: None,
            },
            other => match other.category() {
                ErrorCategory::Interrupted | ErrorCategory::Timeout | ErrorCategory::ConnectionLost => {
                    CsvImportOutcome::Unknown {
                        error: info(),
                        lines: None,
                    }
                }
                _ => CsvImportOutcome::RolledBack {
                    error: info(),
                    lines: None,
                },
            },
        },
        OperationError::Sql(_) | OperationError::Build(_) | OperationError::Browse(_) => CsvImportOutcome::RolledBack {
            error: info(),
            lines: None,
        },
        OperationError::Cancelled | OperationError::Panicked(_) | OperationError::Closed => CsvImportOutcome::Unknown {
            error: info(),
            lines: None,
        },
    }
}

fn line(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

async fn blocking<T, F>(tasks: &Tasks, work: F) -> Result<T, CoreError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CoreError> + Send + 'static,
{
    let runner = tasks.clone();
    on_runtime(tasks, async move {
        runner
            .spawn_blocking_task(work)
            .await
            .map_err(|failure| CoreError::failed("ffi.panicked", failure.to_string()))?
    })
    .await
}

impl From<CsvReadOptions> for CsvImportOptions {
    fn from(options: CsvReadOptions) -> Self {
        Self {
            delimiter: match options.delimiter {
                CsvDelimiterTag::Comma => CsvDelimiter::Comma,
                CsvDelimiterTag::Semicolon => CsvDelimiter::Semicolon,
                CsvDelimiterTag::Tab => CsvDelimiter::Tab,
                CsvDelimiterTag::Pipe => CsvDelimiter::Pipe,
            },
            has_header: options.has_header,
            null_marker: options.null_text,
        }
    }
}

impl From<CsvRowError> for CsvRowFault {
    fn from(error: CsvRowError) -> Self {
        Self {
            line: line(error.line),
            column: error.column,
            text: error.text,
            reason: error.reason.code().to_owned(),
        }
    }
}

impl From<JsonImportFormatTag> for JsonImportFormat {
    fn from(format: JsonImportFormatTag) -> Self {
        match format {
            JsonImportFormatTag::Array => Self::Array,
            JsonImportFormatTag::Lines => Self::Lines,
        }
    }
}

impl std::fmt::Debug for CsvImport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CsvImport")
            .field("table", &self.table)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for JsonImport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsonImport")
            .field("table", &self.table)
            .finish_non_exhaustive()
    }
}
