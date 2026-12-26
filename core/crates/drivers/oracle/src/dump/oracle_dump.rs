use tablepro_core::column::{ColumnInfo, ColumnKind, ReadForm, ResultColumn};
use tablepro_core::dialect::{LiteralError, SqlDialect};
use tablepro_core::dump::{DumpDialect, DumpInsert, DumpStatement, DumpValue};
use tablepro_core::value::Value;

use super::dump_values::written_value;

// A statement of its own for each row takes a round trip and a commit when the file is read back. Past about a hundred
// to a block, the server spends longer compiling than it saves.
const ROWS_PER_BLOCK: usize = 50;
// SQL*Plus refuses a line of 5,000 characters.
const LINE_WIDTH: usize = 1_000;

#[derive(Debug)]
pub(crate) struct OracleDump;

impl DumpDialect for OracleDump {
    // Only a comment, as the settings are SQL*Plus's own commands and no other client reads them.
    fn header(&self) -> String {
        "-- In SQL*Plus, run SET DEFINE OFF first, with NLS_LANG set to .AL32UTF8.\n".to_owned()
    }

    fn statement(&self, statement: &DumpStatement) -> String {
        let sql = &statement.sql;
        // A line comment would take the semicolon after it.
        let ends_in_comment = sql.lines().last().is_some_and(|line| line.contains("--"));
        match (statement.body, ends_in_comment) {
            (true, _) => format!("{sql}\n/\n"),
            (false, true) => format!("{sql}\n;\n"),
            (false, false) => format!("{sql};\n"),
        }
    }

    // JSON as text says nothing of a value that JSON itself has no type for, and an empty LOB reads as NULL.
    fn read_form(&self, column: &ColumnInfo) -> ReadForm {
        match (&column.column_type.kind, column.column_type.name.as_str()) {
            (ColumnKind::Json { .. }, _) | (_, "CLOB" | "NCLOB" | "BLOB") => ReadForm::ServerText,
            _ => column.column_type.read_form,
        }
    }

    fn value(
        &self,
        dialect: &dyn SqlDialect,
        value: &Value,
        column: &ResultColumn,
        declared: Option<&ColumnInfo>,
        variable: &str,
    ) -> Result<DumpValue, LiteralError> {
        written_value(dialect, value, column, declared, variable)
    }

    fn insert_rows(&self, _dialect: &dyn SqlDialect) -> usize {
        ROWS_PER_BLOCK
    }

    fn insert(&self, insert: &DumpInsert<'_>) -> DumpStatement {
        if let ([row], []) = (insert.rows, insert.variables) {
            return DumpStatement::new(insert_row(insert.head, row));
        }
        let mut block = String::new();
        if !insert.variables.is_empty() {
            block.push_str("DECLARE\n");
            for variable in insert.variables {
                block.push_str(&format!("{};\n", variable.declaration));
            }
        }
        block.push_str("BEGIN\n");
        for variable in insert.variables {
            block.push_str(&variable.assignment);
        }
        for row in insert.rows {
            block.push_str(&insert_row(insert.head, row));
            block.push_str(";\n");
        }
        block.push_str("END;");
        DumpStatement::body(block)
    }
}

fn insert_row(head: &str, values: &[String]) -> String {
    let mut sql = match head.len() > LINE_WIDTH {
        // Oracle takes no name with a double quote in it, so these stand between two names.
        true => head.replace("\", \"", "\",\n\""),
        false => head.to_owned(),
    };
    sql.push_str(" (");
    let mut width = sql.len() - sql.rfind('\n').map_or(0, |at| at + 1);
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            sql.push_str(", ");
        }
        if width + value.len() > LINE_WIDTH {
            sql.push('\n');
            width = 0;
        }
        sql.push_str(value);
        width = match value.rfind('\n') {
            Some(at) => value.len() - at,
            None => width + value.len() + 2,
        };
    }
    sql.push(')');
    sql
}

#[cfg(test)]
mod tests {
    use tablepro_core::dump::DumpVariable;

    use super::*;

    fn row(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn a_unit_ends_in_a_slash_and_a_comment_never_hides_a_semicolon() {
        assert_eq!(
            OracleDump.statement(&DumpStatement::body("BEGIN NULL; END;")),
            "BEGIN NULL; END;\n/\n"
        );
        assert_eq!(OracleDump.statement(&DumpStatement::new("SELECT 1")), "SELECT 1;\n");
        assert_eq!(
            OracleDump.statement(&DumpStatement::new("SELECT 1 -- one")),
            "SELECT 1 -- one\n;\n"
        );
    }

    #[test]
    fn rows_share_a_block_with_the_values_built_ahead_of_them() {
        let statement = OracleDump.insert(&DumpInsert {
            head: "INSERT INTO t (a, b) VALUES",
            rows: &[row(&["1", "v1"]), row(&["2", "NULL"])],
            variables: &[DumpVariable {
                declaration: "v1 CLOB".to_owned(),
                assignment: "v1 := 'x';\n".to_owned(),
            }],
        });

        assert!(statement.body);
        assert_eq!(
            statement.sql,
            "DECLARE\nv1 CLOB;\nBEGIN\nv1 := 'x';\nINSERT INTO t (a, b) VALUES (1, v1);\nINSERT INTO t (a, b) VALUES (2, \
             NULL);\nEND;"
        );
    }

    #[test]
    fn a_row_of_its_own_needs_no_block() {
        let statement = OracleDump.insert(&DumpInsert {
            head: "INSERT INTO t (a) VALUES",
            rows: &[row(&["1"])],
            variables: &[],
        });

        assert_eq!(statement, DumpStatement::new("INSERT INTO t (a) VALUES (1)"));
    }

    #[test]
    fn no_line_of_a_wide_row_is_longer_than_sql_plus_reads() {
        let wide = "'x'".repeat(900);
        let names: Vec<String> = (0..600).map(|name| format!("\"COLUMN_{name}\"")).collect();
        let sql = insert_row(
            &format!("INSERT INTO t ({}) VALUES", names.join(", ")),
            &row(&["1", &wide, &wide, "2"]),
        );

        assert!(sql.lines().all(|line| line.len() < 5_000));
    }
}
