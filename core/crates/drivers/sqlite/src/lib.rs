//! The SQLite driver: one database file, one workspace connection, and
//! an editor session per tab on a connection of its own.

// Links the SQLite that reads encrypted files, which sqlx then calls.
#[cfg(any(not(target_vendor = "apple"), feature = "sqlcipher"))]
use sqlcipher_sys as _;

mod attach_guard;
mod autocommit;
mod backup;
mod capabilities;
mod catalog;
mod cipher;
mod cipher_default;
mod column_origins;
mod connection;
mod create_file;
mod ddl;
mod deadline;
mod decode;
mod dialect;
mod driver;
mod dump;
mod editor_session;
mod encode;
mod errors;
mod foreign_key_verification;
mod index_sql;
mod interrupt;
mod lock_wait;
mod metadata;
mod open;
mod opened_file;
mod read_guard;
mod result_stream;
mod sqlite_pooled;
mod sqlite_standalone;
mod statement_limit;
mod write_batch;

pub use catalog::{SQLITE_MIN_VERSION, SqliteVersion, check_runtime_version};
pub use dialect::SqliteDialect;
pub use driver::{SqliteDriver, WORKSPACE_POOL_MAX_SIZE};
