use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::ScriptPlan;
use tablepro_core::{CatalogBudget, DriverError};

use crate::catalog_reader::{CatalogRow, optional_text};

// SQLite parses every CREATE statement of a file when it reads the schema, and the catalog reads parse each again, so
// a crafted file's statement is capped far past any real table's, below SQLite's 1 GB default (sqlite.org/limits.html).
// A schema with a longer one does not open: SQLite reports it malformed.
pub const MAX_STATEMENT_BYTES: i32 = 10_000_000;

// SQLite reads a stored CREATE text only to its first statement's end and ignores the rest, which a crafted file can
// make as long as any value. Every read takes a stored text only up to the cap: `capped` selects it as `sql`, NULL past
// the cap, beside `sql_too_long`, and `stored_sql` reads the two and keeps the first statement.
pub(crate) fn capped(column: &str) -> String {
    let bytes = byte_length(column);
    format!(
        "CASE WHEN {bytes} <= {MAX_STATEMENT_BYTES} THEN {column} END AS sql, \
         {bytes} > {MAX_STATEMENT_BYTES} AS sql_too_long"
    )
}

// octet_length of a column takes the length from the record without reading the value.
pub(crate) fn byte_length(column: &str) -> String {
    format!("octet_length({column})")
}

pub(crate) fn stored_sql(row: &dyn CatalogRow) -> Result<Option<String>, DriverError> {
    if row.integer("sql_too_long")? == Some(1) {
        return Err(DriverError::CatalogTooLarge {
            limit_bytes: u64::try_from(MAX_STATEMENT_BYTES).unwrap_or(u64::MAX),
        });
    }
    Ok(optional_text(row, "sql")?.map(first_statement))
}

// SQLite stores a statement without its terminator, so only a crafted text has one, and the rest stays as stored.
pub(crate) fn first_statement(mut sql: String) -> String {
    let end = ScriptPlan::first_statement_end(&sql, SqlGrammar::Sqlite);
    if end < sql.len() {
        let kept = sql.get(..end).map_or(end, |statement| statement.trim_end().len());
        sql.truncate(kept);
        sql.shrink_to_fit();
    }
    sql
}

// sqlparser holds up to about 420 bytes for each byte it parses, measured on an IN list of one-digit numbers, so a parse
// of stored text has to fit beside what the read holds.
const PARSED_BYTES_PER_BYTE: usize = 512;

pub(crate) fn parse_fits(budget: &CatalogBudget, text: &str) -> Result<(), DriverError> {
    budget.fits(text.len().saturating_mul(PARSED_BYTES_PER_BYTE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_text_keeps_its_first_statement_and_a_module_argument_its_semicolon() {
        let cut = |sql: &str| first_statement(sql.to_owned());

        assert_eq!(cut("CREATE TABLE t (a) ; DROP TABLE t"), "CREATE TABLE t (a)");
        assert_eq!(
            cut("CREATE VIRTUAL TABLE v USING fts4(a;b)"),
            "CREATE VIRTUAL TABLE v USING fts4(a;b)"
        );
        assert_eq!(
            cut("CREATE VIRTUAL TABLE v USING fts4(a;b); SELECT 1"),
            "CREATE VIRTUAL TABLE v USING fts4(a;b)"
        );
        assert_eq!(
            cut("CREATE VIEW v AS SELECT 1 -- a note"),
            "CREATE VIEW v AS SELECT 1 -- a note"
        );
    }
}
