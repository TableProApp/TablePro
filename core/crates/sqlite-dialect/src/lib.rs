//! What SQLite's SQL and its catalog mean, apart from how a statement
//! reaches SQLite: the dialect, the structure plans, the dump and the
//! catalog reads. A driver hands over a [`CatalogReader`] that runs one
//! query, and the reads here do the rest.

mod catalog;
mod catalog_reader;
mod ddl;
mod dialect;
mod dump;
mod foreign_key_check;
mod foreign_key_verification;
mod index_sql;
pub mod metadata;
mod pending_column;
pub mod result_code;
mod script;
mod stored_text;

pub use catalog::{
    MAIN_SCHEMA, SQLITE_MIN_VERSION, SqliteVersion, check_runtime_version, declared_result_type, result_column_type,
};
pub use catalog_reader::{CatalogParam, CatalogQuery, CatalogReader, CatalogRow, RowVisitor};
pub use dialect::{D1_LARGE_INTEGER_PREFIX, SqliteDialect, d1_marks_integers};
pub use dump::read_dump_catalog;
pub use foreign_key_check::ForeignKeyVerification;
pub use pending_column::PendingColumns;
pub use script::{first_word, reports_changes, script_plan, split_statements};
pub use stored_text::MAX_STATEMENT_BYTES;
