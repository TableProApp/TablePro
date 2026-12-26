use crate::column::{ColumnInfo, ReadForm, ResultColumn};
use crate::dialect::{LiteralError, SqlDialect};
use crate::value::Value;

use super::DumpStatement;

/// One value as an INSERT of the file names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpValue {
    pub sql: String,
    pub variable: Option<DumpVariable>,
}

/// Holds a value too large for a literal, built ahead of the row that
/// names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpVariable {
    pub declaration: String,
    pub assignment: String,
}

impl DumpVariable {
    pub(super) fn len(&self) -> usize {
        self.declaration.len() + self.assignment.len()
    }
}

/// Rows on their way into one statement of the file.
#[derive(Debug, Clone, Copy)]
pub struct DumpInsert<'a> {
    /// `INSERT INTO table (columns) VALUES`.
    pub head: &'a str,
    /// Each row's values, in the order of the columns.
    pub rows: &'a [Vec<String>],
    pub variables: &'a [DumpVariable],
}

/// How one engine writes a SQL dump and runs one back.
///
/// Reached through `SqlDialect::dump`, which is `None` for an engine the
/// app does not dump. A file written here loads with the engine's own
/// client as well as with TablePro's import.
pub trait DumpDialect: Send + Sync + std::fmt::Debug {
    /// Whether the app writes a dump of this server. One it only runs
    /// files on says no, and still takes an import.
    fn writes(&self) -> bool {
        true
    }

    /// What follows TablePro's comment lines at the top of the file.
    fn header(&self) -> String {
        String::new()
    }

    fn footer(&self) -> String {
        String::new()
    }

    /// The comment line that names the object after it, `text` free of
    /// line breaks already.
    fn comment(&self, text: &str) -> String {
        format!("\n-- {text}\n")
    }

    /// One statement as the engine's client reads it from a file.
    fn statement(&self, statement: &DumpStatement) -> String {
        format!("{};\n", statement.sql)
    }

    /// The statement that lets an INSERT set the table's identity column,
    /// or stops letting it.
    fn identity_insert(&self, _table_sql: &str, _on: bool) -> Option<String> {
        None
    }

    /// How a dump reads `column`, where the way the grid does would lose
    /// what tells two values apart.
    fn read_form(&self, column: &ColumnInfo) -> ReadForm {
        column.column_type.read_form
    }

    /// `column` as the read returned it, and `declared` as the table has
    /// it, which can be a type the read had to convert. `variable` is a
    /// name nothing else in the statement has.
    fn value(
        &self,
        dialect: &dyn SqlDialect,
        value: &Value,
        column: &ResultColumn,
        _declared: Option<&ColumnInfo>,
        _variable: &str,
    ) -> Result<DumpValue, LiteralError> {
        Ok(DumpValue {
            sql: dialect.literal(value, &column.column_type)?,
            variable: None,
        })
    }

    /// The most rows `insert` is given at once.
    fn insert_rows(&self, dialect: &dyn SqlDialect) -> usize {
        dialect.insert_batch_limits().rows
    }

    fn insert(&self, insert: &DumpInsert<'_>) -> DumpStatement {
        let rows: Vec<String> = insert
            .rows
            .iter()
            .map(|values| format!("({})", values.join(", ")))
            .collect();
        DumpStatement::new(format!("{}\n{}", insert.head, rows.join(",\n")))
    }

    /// Whether a CREATE or DROP rolls back with its transaction, so an
    /// import can run as one.
    fn transactional_ddl(&self) -> bool {
        false
    }

    fn begin(&self) -> &'static str {
        "BEGIN"
    }

    fn commit(&self) -> &'static str {
        "COMMIT"
    }

    fn rollback(&self) -> &'static str {
        "ROLLBACK"
    }

    /// What runs right after `begin` in an import that is one
    /// transaction.
    fn after_begin(&self) -> &'static [&'static str] {
        &[]
    }
}
