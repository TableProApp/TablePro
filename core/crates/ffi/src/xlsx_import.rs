use std::sync::{Arc, Mutex, PoisonError};

use tablepro_core::dialect::SqlDialect;
use tablepro_core::edit::CellInput;
use tablepro_core::export::CsvDelimiter;
use tablepro_core::import::{
    CsvImportOptions, ImportColumn, MAX_PREVIEW_ROWS, MAX_XLSX_FILE_BYTES, XlsxImportError, XlsxImportOptions,
    list_xlsx_sheets, plan_import, read_xlsx_sheet, row_to_cells, suggest_mapping,
};
use tablepro_core::meta::TableRef;
use tablepro_core::WriteKind;
use tablepro_session::runtime::Tasks;
use tablepro_session::{OperationKind, Session};

use crate::cancel_token::{CancelToken, token};
use crate::catalog::TableName;
use crate::error::CoreError;
use crate::import::{
    CsvImportCheck, CsvImportOutcome, CsvPreview, CsvRowFault, ImportColumnInfo, Planned, Plans, blocking, failed,
    read_file, safe_mode_changed, with_time_for,
};
use crate::row_edits::{SaveGate, save_gate};
use crate::runtime::on_runtime;
use crate::session::DatabaseSession;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct XlsxReadOptions {
    pub sheet_index: u32,
    pub has_header: bool,
    pub null_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct XlsxSheetRecord {
    pub name: String,
}

/// A table's columns as an XLSX import writes them, and the import planned last.
#[derive(uniffi::Object)]
pub struct XlsxImport {
    session: Arc<Session>,
    tasks: Tasks,
    table: TableRef,
    columns: Arc<[ImportColumn]>,
    plans: Mutex<Plans>,
}

#[uniffi::export]
impl DatabaseSession {
    /// Opens an XLSX import session for `table` using its current column definitions.
    pub async fn open_xlsx_import(
        &self,
        table: TableName,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<XlsxImport>, CoreError> {
        let session = self.session().clone();
        let tasks = self.tasks().clone();
        let cancel = token(cancel);
        on_runtime(self.tasks(), async move {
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
            Ok(Arc::new(XlsxImport {
                session,
                tasks,
                table,
                columns,
                plans: Mutex::new(Plans::default()),
            }))
        })
        .await
    }
}

#[uniffi::export]
impl XlsxImport {
    pub fn columns(&self) -> Vec<ImportColumnInfo> {
        self.columns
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

    pub async fn sheets(&self, path: String) -> Result<Vec<XlsxSheetRecord>, CoreError> {
        blocking(&self.tasks, move || {
            let bytes = read_file(&path, MAX_XLSX_FILE_BYTES)?;
            let sheets = list_xlsx_sheets(&bytes).map_err(read_error)?;
            Ok(sheets
                .into_iter()
                .map(|sheet| XlsxSheetRecord { name: sheet.name })
                .collect())
        })
        .await
    }

    pub async fn preview(&self, path: String, options: XlsxReadOptions) -> Result<CsvPreview, CoreError> {
        let options = XlsxImportOptions::from(options);
        blocking(&self.tasks, move || {
            let bytes = read_file(&path, MAX_XLSX_FILE_BYTES)?;
            let sheet = read_xlsx_sheet(&bytes, &options, Some(MAX_PREVIEW_ROWS)).map_err(read_error)?;
            Ok(CsvPreview {
                headers: sheet.headers,
                rows: sheet.rows,
                truncated: sheet.truncated,
            })
        })
        .await
    }

    pub fn suggest_mapping(&self, headers: Vec<String>) -> Vec<Option<u32>> {
        suggest_mapping(&headers, &self.columns)
            .into_iter()
            .map(|field| field.and_then(|field| u32::try_from(field).ok()))
            .collect()
    }

    pub async fn plan(
        &self,
        path: String,
        options: XlsxReadOptions,
        mapping: Vec<Option<u32>>,
    ) -> Result<CsvImportCheck, CoreError> {
        if mapping.len() != self.columns.len() {
            return Err(CoreError::failed(
                "import.mapping_invalid",
                format!("{} fields mapped for {} columns", mapping.len(), self.columns.len()),
            ));
        }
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
        let columns = self.columns.clone();
        let table = self.table.clone();
        let options = XlsxImportOptions::from(options);
        let planned = blocking(&self.tasks, move || {
            plan_file(id, &path, &options, &mapping, &columns, &table, &*dialect, gate)
        })
        .await?;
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
            let mut plans = self.plans();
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

    pub async fn run(
        &self,
        plan: u64,
        confirmed: bool,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<CsvImportOutcome, CoreError> {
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
            let batch = planned.batch.clone();
            let gate = planned.gate;
            let written = session
                .run_cancellable(
                    OperationKind::Save(WriteKind::RowChanges),
                    &cancel,
                    move |lease, options| {
                        let (batch, gated) = (batch.clone(), gated.clone());
                        async move {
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
}

impl XlsxImport {
    fn plans(&self) -> std::sync::MutexGuard<'_, Plans> {
        self.plans.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one call, from plan, with what it read from the import"
)]
fn plan_file(
    id: u64,
    path: &str,
    options: &XlsxImportOptions,
    mapping: &[Option<u32>],
    columns: &[ImportColumn],
    table: &TableRef,
    dialect: &dyn SqlDialect,
    gate: SaveGate,
) -> Result<Result<Option<Planned>, CsvRowFault>, CoreError> {
    let bytes = read_file(path, MAX_XLSX_FILE_BYTES)?;
    let sheet = read_xlsx_sheet(&bytes, options, None).map_err(read_error)?;
    drop(bytes);
    if sheet.rows.is_empty() {
        return Ok(Ok(None));
    }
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
    let csv_options = CsvImportOptions {
        delimiter: CsvDelimiter::Comma,
        has_header: options.has_header,
        null_marker: options.null_marker.clone(),
    };
    let first_line = if options.has_header { 2 } else { 1 };
    let mut rows: Vec<Vec<CellInput>> = Vec::with_capacity(sheet.rows.len());
    for (index, row) in sheet.rows.into_iter().enumerate() {
        match row_to_cells(&row, &mapping, columns, &csv_options, first_line + index, dialect) {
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
        rows: count,
        gate,
    })))
}

fn read_error(error: XlsxImportError) -> CoreError {
    let code = match &error {
        XlsxImportError::InvalidArchive => "import.xlsx_invalid",
        XlsxImportError::NoSheets => "import.xlsx_no_sheets",
        XlsxImportError::SheetOutOfRange { .. } => "import.xlsx_sheet_out_of_range",
        XlsxImportError::MalformedXml | XlsxImportError::MissingSheet => "import.xlsx_malformed",
        XlsxImportError::EntryTooLarge { .. } | XlsxImportError::TotalSizeTooLarge { .. } => "import.too_large",
        XlsxImportError::TooManySharedStrings { .. } => "import.xlsx_too_many_strings",
        XlsxImportError::TooManyFields { .. } => "import.too_many_fields",
        XlsxImportError::TooManyRows { .. } => "import.xlsx_too_many_rows",
    };
    CoreError::failed(code, error.to_string())
}

impl From<XlsxReadOptions> for XlsxImportOptions {
    fn from(options: XlsxReadOptions) -> Self {
        Self {
            sheet_index: usize::try_from(options.sheet_index).unwrap_or(usize::MAX),
            has_header: options.has_header,
            null_marker: options.null_text,
        }
    }
}

impl std::fmt::Debug for XlsxImport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XlsxImport")
            .field("table", &self.table)
            .finish_non_exhaustive()
    }
}
