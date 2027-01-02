//! Reading a file or pasted text into a table, or a SQL file into a
//! connection, which is the other direction from `export` and `dump`.

mod csv_import;
mod import_column;
mod import_plan;
mod paste;
mod pasted_rows;
mod pasted_table;
mod sql_file;
mod sql_import;
mod xlsx_import;

pub use csv_import::{
    CsvImportOptions, CsvRowError, CsvSheet, ImportError, MAX_CSV_FILE_BYTES, MAX_FIELDS, MAX_PREVIEW_ROWS, cell_for,
    read_csv, row_to_cells, suggest_mapping,
};
pub use import_column::ImportColumn;
pub use import_plan::{ImportPlan, plan_import};
pub use paste::{PASTE_CONFIRM_ROWS, PasteRead, PasteSource, read_paste};
pub use pasted_rows::PastedRows;
pub use pasted_table::{MAX_PASTED_CELLS, MAX_PASTED_ROWS, PastedTable};
pub use sql_file::{SqlFileError, SqlFileReader};
pub use sql_import::{
    MAX_KEPT_FAILURES, SqlImportEnd, SqlImportErrorPolicy, SqlImportFailure, SqlImportFault, SqlImportOptions,
    SqlImportProgress, SqlImportReport, TransactionOutcome, run_sql_import,
};
pub use xlsx_import::{
    MAX_ENTRY_UNCOMPRESSED_BYTES, MAX_SHARED_STRINGS, MAX_SHEET_ROWS, MAX_TOTAL_UNCOMPRESSED_BYTES,
    MAX_XLSX_FILE_BYTES, XlsxImportError, XlsxImportOptions, XlsxSheetInfo, format_excel_serial, list_xlsx_sheets,
    read_xlsx_sheet,
};
