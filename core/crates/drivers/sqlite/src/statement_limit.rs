use sqlx::sqlite::SqliteConnection as SqlxConnection;
use tablepro_core::DriverError;
use tablepro_sqlite_dialect::MAX_STATEMENT_BYTES;

use crate::errors::map_error;

// SQLite's default, set because a build can raise it: sqlparser drops and renders an expression one call per level, and
// a stored statement's expressions are no deeper than SQLite let it load.
const MAX_EXPRESSION_DEPTH: i32 = 1_000;

pub(crate) async fn install(connection: &mut SqlxConnection) -> Result<(), DriverError> {
    let mut handle = connection.lock_handle().await.map_err(map_error)?;
    let raw = handle.as_raw_handle();
    // SAFETY: `raw` comes from the locked handle, so the connection is open and nothing runs on it meanwhile.
    unsafe {
        libsqlite3_sys::sqlite3_limit(
            raw.as_ptr(),
            libsqlite3_sys::SQLITE_LIMIT_SQL_LENGTH,
            MAX_STATEMENT_BYTES,
        );
        libsqlite3_sys::sqlite3_limit(
            raw.as_ptr(),
            libsqlite3_sys::SQLITE_LIMIT_EXPR_DEPTH,
            MAX_EXPRESSION_DEPTH,
        );
    };
    Ok(())
}
