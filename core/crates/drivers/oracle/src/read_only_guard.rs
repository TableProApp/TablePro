use tablepro_core::sql_syntax::{SqlGrammar, StatementAccess, statement_access};
use tablepro_core::{DriverError, ReadOnlyRefusal};

use crate::statement_role::StatementRole;

// Oracle has no read-only session, so the login's own privileges are the guarantee the connect dialog states. A
// query changes no rows, and SET TRANSACTION READ ONLY would add only an error on a table changed a moment ago
// (ORA-01466).
pub(crate) fn refuse_writes(sql: &str) -> Result<(), DriverError> {
    let reads = StatementRole::of(sql) == StatementRole::Query
        && statement_access(sql, SqlGrammar::Oracle) == StatementAccess::Read;
    match reads {
        true => Ok(()),
        false => Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_query_is_exported() {
        assert!(refuse_writes("SELECT * FROM t").is_ok());
        for sql in [
            "DELETE FROM t",
            "BEGIN NULL; END;",
            "DROP TABLE t",
            "ALTER SESSION SET a = 1",
        ] {
            assert!(refuse_writes(sql).is_err(), "{sql}");
        }
    }
}
