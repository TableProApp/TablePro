//! Telling a read from a write without the server.
//!
//! D1 has no read-only connection and the REST API has no describe, so
//! the driver decides from the statement's first word. The test is
//! deliberately strict: only a statement that plainly reads is allowed,
//! so no write slips through on a read-only connection. A `WITH`-led read
//! or a read `PRAGMA` is refused, since either word can also lead a write.

use tablepro_core::{DriverError, ReadOnlyRefusal};
use tablepro_sqlite_dialect::first_word;

/// Whether the statement plainly reads.
pub(crate) fn only_reads(sql: &str) -> bool {
    first_word(sql).is_some_and(|word| {
        ["SELECT", "VALUES", "EXPLAIN"]
            .iter()
            .any(|read| word.eq_ignore_ascii_case(read))
    })
}

/// Refuse a statement that is not plainly a read.
pub(crate) fn ensure_read(sql: &str) -> Result<(), DriverError> {
    match only_reads(sql) {
        true => Ok(()),
        false => Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_read_passes_and_anything_else_is_refused() {
        assert!(only_reads("SELECT 1"));
        assert!(only_reads("  values (1)"));
        assert!(only_reads("/* c */ EXPLAIN QUERY PLAN SELECT 1"));
        assert!(!only_reads("WITH x AS (SELECT 1) SELECT * FROM x"));
        assert!(!only_reads("PRAGMA table_info(t)"));
        assert!(!only_reads("UPDATE t SET a = 1"));
        assert!(!only_reads("DROP TABLE t"));
        assert!(ensure_read("SELECT 1").is_ok());
        assert!(ensure_read("DELETE FROM t").is_err());
    }
}
