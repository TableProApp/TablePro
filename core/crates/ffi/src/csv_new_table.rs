use std::io::Read;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tablepro_core::import::{
    CsvImportOptions, ImportError, MAX_CSV_FILE_BYTES, MAX_INFER_ROWS, MAX_PREVIEW_ROWS, NewTableColumnSpec,
    NewTableImportError, plan_new_table_import, propose_columns, read_csv,
};
use tablepro_core::meta::TableRef;
use tablepro_core::{CallOptions, DriverError, ErrorCategory, WriteBatch};
use tablepro_session::runtime::Tasks;
use tablepro_session::{OperationError, OperationKind, Session};

use crate::cancel_token::{CancelToken, token};
use crate::error::CoreError;
use crate::import::{CsvReadOptions, CsvRowFault, LineSpan};
use crate::row_edits::{SaveGate, save_gate};
use crate::runtime::on_runtime;
use crate::session::DatabaseSession;

const TIME_PER_STATEMENT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NewTableColumnArg {
    pub field: u32,
    pub name: String,
    pub type_name: String,
    pub nullable: bool,
    pub primary_key: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NewTablePreview {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub truncated: bool,
    pub columns: Vec<NewTableColumnArg>,
    pub type_suggestions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CsvNewTableCheck {
    Ready {
        plan: u64,
        rows: u64,
        statements: Vec<String>,
        gate: SaveGate,
    },
    RowRefused {
        fault: CsvRowFault,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CsvNewTableOutcome {
    Imported {
        rows: u64,
        table_created: bool,
    },
    RolledBack {
        error: Box<crate::error::ErrorInfo>,
        lines: Option<LineSpan>,
        table_created: bool,
    },
    Unknown {
        error: Box<crate::error::ErrorInfo>,
        lines: Option<LineSpan>,
        table_created: bool,
    },
}

#[derive(Default)]
struct NewTablePlans {
    last: u64,
    ready: Option<PlannedNewTable>,
}

struct PlannedNewTable {
    id: u64,
    ddl_batch: Arc<WriteBatch>,
    rows_batch: Option<Arc<WriteBatch>>,
    step_rows: Vec<Range<usize>>,
    first_line: usize,
    rows: usize,
    gate: SaveGate,
}

#[derive(uniffi::Object)]
pub struct CsvNewTableImport {
    session: Arc<Session>,
    tasks: Tasks,
    plans: Mutex<NewTablePlans>,
}

#[uniffi::export]
impl DatabaseSession {
    pub fn open_csv_new_table_import(&self) -> Result<Arc<CsvNewTableImport>, CoreError> {
        let dialect = self
            .session()
            .current_dialect()
            .ok_or_else(|| CoreError::failed("ffi.not_connected", "the session has no connection"))?;
        if dialect.ddl().is_none() {
            return Err(CoreError::failed(
                "import.new_table_unsupported",
                "the engine does not support creating tables here",
            ));
        }
        Ok(Arc::new(CsvNewTableImport {
            session: self.session().clone(),
            tasks: self.tasks().clone(),
            plans: Mutex::new(NewTablePlans::default()),
        }))
    }
}

#[uniffi::export]
impl CsvNewTableImport {
    pub async fn preview(&self, path: String, options: CsvReadOptions) -> Result<NewTablePreview, CoreError> {
        let dialect = self
            .session
            .current_dialect()
            .ok_or_else(|| CoreError::failed("ffi.not_connected", "the session has no connection"))?;
        if dialect.ddl().is_none() {
            return Err(CoreError::failed(
                "import.new_table_unsupported",
                "the engine does not support creating tables here",
            ));
        }
        let options = CsvImportOptions::from(options);
        blocking(&self.tasks, move || {
            let Some(ddl) = dialect.ddl() else {
                return Err(CoreError::failed(
                    "import.new_table_unsupported",
                    "the engine does not support creating tables here",
                ));
            };
            let bytes = read_file(&path)?;
            let sample_limit = MAX_INFER_ROWS.max(MAX_PREVIEW_ROWS);
            let mut sheet = read_csv(&bytes, &options, Some(sample_limit)).map_err(read_error)?;
            let columns = propose_columns(&sheet, &options.null_marker, ddl)
                .into_iter()
                .map(|col| NewTableColumnArg {
                    field: u32::try_from(col.field).unwrap_or(u32::MAX),
                    name: col.name,
                    type_name: col.type_name,
                    nullable: col.nullable,
                    primary_key: col.primary_key,
                })
                .collect();
            let type_suggestions = ddl.type_suggestions().iter().map(|s| (*s).to_owned()).collect();
            if sheet.rows.len() > MAX_PREVIEW_ROWS {
                sheet.rows.truncate(MAX_PREVIEW_ROWS);
                sheet.truncated = true;
            }
            Ok(NewTablePreview {
                headers: sheet.headers,
                rows: sheet.rows,
                truncated: sheet.truncated,
                columns,
                type_suggestions,
            })
        })
        .await
    }

    pub async fn plan(
        &self,
        path: String,
        schema: Option<String>,
        table_name: String,
        options: CsvReadOptions,
        columns: Vec<NewTableColumnArg>,
    ) -> Result<CsvNewTableCheck, CoreError> {
        let trimmed_name = table_name.trim().to_owned();
        if trimmed_name.is_empty() {
            return Err(CoreError::failed(
                "import.table_name_empty",
                "enter a name for the new table",
            ));
        }
        let specs = validate_column_specs(columns)?;
        let id = {
            let mut plans = self.plans();
            plans.last = plans.last.wrapping_add(1);
            plans.ready = None;
            plans.last
        };
        let dialect = self
            .session
            .current_dialect()
            .ok_or_else(|| CoreError::failed("ffi.not_connected", "the session has no connection"))?;
        let gate = save_gate(self.session.safe_mode());
        let schema = schema.filter(|s| !s.trim().is_empty());
        let table = TableRef::new(schema, trimmed_name);
        let options = CsvImportOptions::from(options);
        let planned = blocking(&self.tasks, move || {
            plan_new_table_file(id, &path, &options, &table, &specs, &*dialect, gate)
        })
        .await?;
        self.record_new_table_plan(id, planned)
    }

    pub async fn run(
        &self,
        plan: u64,
        confirmed: bool,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<CsvNewTableOutcome, CoreError> {
        let planned = {
            let mut plans = self.plans();
            let Some(planned) = plans.ready.as_ref().filter(|planned| planned.id == plan) else {
                return Err(CoreError::failed("import.not_planned", "no import is planned"));
            };
            if planned.gate == SaveGate::Confirm && !confirmed {
                return Err(CoreError::failed(
                    "import.not_confirmed",
                    "Safe Mode asks before this import and it was not answered",
                ));
            }
            match save_gate(self.session.safe_mode()) {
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
        let session = self.session.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let gated = session.clone();
            let ddl_batch = planned.ddl_batch.clone();
            let gate = planned.gate;
            let created = session
                .run_cancellable(
                    OperationKind::Save(tablepro_core::WriteKind::SchemaChanges),
                    &cancel,
                    move |lease, options| {
                        let (ddl_batch, gated) = (ddl_batch.clone(), gated.clone());
                        async move {
                            if save_gate(gated.safe_mode()) != gate {
                                return Ok(Err(safe_mode_changed()));
                            }
                            let options = with_time_for(options, ddl_batch.steps.len());
                            Ok(Ok(lease.write_batch(&ddl_batch, options).await?))
                        }
                    },
                )
                .await;
            match created {
                Ok(Err(refused)) => return Err(refused),
                Err(error) => return Ok(failed(&error, &planned, false)),
                Ok(Ok(_)) => {}
            }

            let Some(rows_batch) = planned.rows_batch.clone() else {
                return Ok(CsvNewTableOutcome::Imported {
                    rows: 0,
                    table_created: true,
                });
            };
            let gated = session.clone();
            let inserted = session
                .run_cancellable(
                    OperationKind::Save(tablepro_core::WriteKind::RowChanges),
                    &cancel,
                    move |lease, options| {
                        let (rows_batch, gated) = (rows_batch.clone(), gated.clone());
                        async move {
                            if save_gate(gated.safe_mode()) != gate {
                                return Ok(Err(safe_mode_changed()));
                            }
                            let options = with_time_for(options, rows_batch.steps.len());
                            Ok(Ok(lease.write_batch(&rows_batch, options).await?))
                        }
                    },
                )
                .await;
            match inserted {
                Ok(Err(refused)) => Ok(CsvNewTableOutcome::RolledBack {
                    error: refused.into_info(),
                    lines: None,
                    table_created: true,
                }),
                Ok(Ok(_)) => Ok(CsvNewTableOutcome::Imported {
                    rows: line_num(planned.rows),
                    table_created: true,
                }),
                Err(error) => Ok(failed(&error, &planned, true)),
            }
        })
        .await
    }
}

impl CsvNewTableImport {
    fn plans(&self) -> std::sync::MutexGuard<'_, NewTablePlans> {
        self.plans.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn record_new_table_plan(
        &self,
        id: u64,
        planned: Result<PlannedNewTable, CsvRowFault>,
    ) -> Result<CsvNewTableCheck, CoreError> {
        match planned {
            Ok(plan) => {
                let mut statements: Vec<String> = plan
                    .ddl_batch
                    .steps
                    .iter()
                    .map(|step| step.statement.sql().to_owned())
                    .collect();
                if let Some(rows_batch) = &plan.rows_batch {
                    statements.extend(rows_batch.steps.iter().map(|step| step.statement.sql().to_owned()));
                }
                let check = CsvNewTableCheck::Ready {
                    plan: plan.id,
                    rows: line_num(plan.rows),
                    statements,
                    gate: plan.gate,
                };
                let mut plans = self.plans();
                if plans.last != id {
                    return Err(CoreError::failed(
                        "import.plan_replaced",
                        "a later plan replaced this one",
                    ));
                }
                plans.ready = Some(plan);
                Ok(check)
            }
            Err(fault) => Ok(CsvNewTableCheck::RowRefused { fault }),
        }
    }
}

fn validate_column_specs(columns: Vec<NewTableColumnArg>) -> Result<Vec<NewTableColumnSpec>, CoreError> {
    let mut seen = std::collections::HashSet::new();
    let mut specs = Vec::with_capacity(columns.len());
    for col in columns {
        let name = col.name.trim().to_owned();
        if name.is_empty() {
            return Err(CoreError::failed(
                "import.column_name_empty",
                "every included column needs a name",
            ));
        }
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(CoreError::failed(
                "import.duplicate_column",
                format!("column '{name}' appears more than once"),
            ));
        }
        specs.push(NewTableColumnSpec {
            field: usize::try_from(col.field).unwrap_or(usize::MAX),
            name,
            type_name: col.type_name,
            nullable: col.nullable,
            primary_key: col.primary_key,
        });
    }
    Ok(specs)
}

fn plan_new_table_file(
    id: u64,
    path: &str,
    options: &CsvImportOptions,
    table: &TableRef,
    specs: &[NewTableColumnSpec],
    dialect: &dyn tablepro_core::dialect::SqlDialect,
    gate: SaveGate,
) -> Result<Result<PlannedNewTable, CsvRowFault>, CoreError> {
    let Some(ddl) = dialect.ddl() else {
        return Err(CoreError::failed(
            "import.new_table_unsupported",
            "the engine does not support creating tables here",
        ));
    };
    let bytes = read_file(path)?;
    let sheet = read_csv(&bytes, options, None).map_err(read_error)?;
    drop(bytes);
    let width = sheet.width();
    if let Some(spec) = specs.iter().find(|spec| spec.field >= width) {
        return Err(CoreError::failed(
            "import.mapping_invalid",
            format!("field {} is past the file's {width} fields", spec.field),
        ));
    }
    let first_line = if options.has_header { 2 } else { 1 };
    let row_count = sheet.rows.len();
    match plan_new_table_import(ddl, dialect, table, specs, &sheet, options) {
        Ok(plan) => {
            let ddl_batch = Arc::new(plan.ddl.into_write_batch(table.clone()));
            let (rows_batch, step_rows) = match plan.rows {
                Some(rows) => (Some(Arc::new(rows.batch)), rows.step_rows),
                None => (None, Vec::new()),
            };
            Ok(Ok(PlannedNewTable {
                id,
                ddl_batch,
                rows_batch,
                step_rows,
                first_line,
                rows: row_count,
                gate,
            }))
        }
        Err(NewTableImportError::Row {
            line,
            column,
            text,
            reason,
        }) => Ok(Err(CsvRowFault {
            line: line_num(line),
            column,
            text,
            reason,
        })),
        Err(NewTableImportError::NoColumns) => Err(CoreError::failed(
            "import.no_table_columns",
            "select at least one column for the new table",
        )),
        Err(NewTableImportError::Ddl(error)) => Err(CoreError::failed("import.ddl_failed", error.to_string())),
        Err(NewTableImportError::Sql { code, message }) => Err(CoreError::failed(code, message)),
    }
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

fn failed(error: &OperationError, planned: &PlannedNewTable, table_created: bool) -> CsvNewTableOutcome {
    let info = || CoreError::from(error).into_info();
    let lines = |step: usize| {
        if !table_created {
            return None;
        }
        planned.step_rows.get(step).map(|rows| LineSpan {
            first: line_num(planned.first_line + rows.start),
            last: line_num(planned.first_line + rows.end.saturating_sub(1)),
        })
    };
    match error {
        OperationError::Driver(driver) => match driver {
            DriverError::RolledBack { statement_index, .. }
            | DriverError::RowGuardFailed { statement_index, .. }
            | DriverError::GuardUnsupported { statement_index } => CsvNewTableOutcome::RolledBack {
                error: info(),
                lines: lines(*statement_index),
                table_created,
            },
            DriverError::PartiallyApplied { statement_index, .. } => CsvNewTableOutcome::Unknown {
                error: info(),
                lines: lines(*statement_index),
                table_created,
            },
            DriverError::ReadOnly(_) => CsvNewTableOutcome::RolledBack {
                error: info(),
                lines: None,
                table_created,
            },
            DriverError::CommitOutcomeUnknown { .. } => CsvNewTableOutcome::Unknown {
                error: info(),
                lines: None,
                table_created,
            },
            other => match other.category() {
                ErrorCategory::Interrupted | ErrorCategory::Timeout | ErrorCategory::ConnectionLost => {
                    CsvNewTableOutcome::Unknown {
                        error: info(),
                        lines: None,
                        table_created,
                    }
                }
                _ => CsvNewTableOutcome::RolledBack {
                    error: info(),
                    lines: None,
                    table_created,
                },
            },
        },
        OperationError::Sql(_) | OperationError::Build(_) | OperationError::Browse(_) => {
            CsvNewTableOutcome::RolledBack {
                error: info(),
                lines: None,
                table_created,
            }
        }
        OperationError::Cancelled | OperationError::Panicked(_) | OperationError::Closed => {
            CsvNewTableOutcome::Unknown {
                error: info(),
                lines: None,
                table_created,
            }
        }
    }
}

fn line_num(value: usize) -> u64 {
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

impl std::fmt::Debug for CsvNewTableImport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CsvNewTableImport").finish_non_exhaustive()
    }
}
