use crate::column::{ColumnInfo, ResultColumn};
use crate::dialect::SqlDialect;
use crate::value::Value;

use super::{DumpDialect, DumpInsert, DumpStatement, DumpVariable};

/// The most rows one INSERT carries, under every engine's own limit:
/// SQL Server takes 1,000 rows in a VALUES list.
const MAX_ROWS: usize = 1_000;

/// The most bytes one INSERT carries, mysqldump's `net_buffer_length`,
/// well under every `max_allowed_packet` MySQL and MariaDB ship with.
pub(crate) const MAX_STATEMENT_BYTES: usize = 1_046_528;

/// A table's rows as multi-row INSERTs with a column list, cut at a row
/// count and a size.
pub(super) struct InsertBatch {
    /// For a table whose every column the server computes, the statement
    /// that inserts one row of defaults, written once per row.
    default_row: Option<String>,
    head: String,
    table_sql: String,
    /// For each result column, whether the INSERT names it. A column the
    /// server computes is left out: every engine refuses a value there.
    written: Vec<bool>,
    /// Each result column as the table declares it.
    declared: Vec<Option<ColumnInfo>>,
    writes_numbered: bool,
    max_rows: usize,
    rows: Vec<Vec<String>>,
    variables: Vec<DumpVariable>,
    /// The number the last variable's name ended in.
    named: usize,
    /// What the rows and the variables add to the statement.
    bytes: usize,
    identity_on: bool,
    /// Per result column, the values that had no literal and went in as
    /// NULL.
    omitted: Vec<u64>,
}

impl InsertBatch {
    /// `None` when no column can be written and the engine has no INSERT
    /// of defaults alone.
    pub(super) fn new(
        dialect: &dyn SqlDialect,
        dump: &dyn DumpDialect,
        table_sql: String,
        columns: &[ResultColumn],
        info: &[ColumnInfo],
        one_row_per_insert: bool,
    ) -> Option<Self> {
        let described = |name: &str| info.iter().find(|column| column.name == name);
        let declared: Vec<Option<ColumnInfo>> = columns.iter().map(|column| described(&column.name).cloned()).collect();
        let written: Vec<bool> = declared
            .iter()
            .map(|info| info.as_ref().is_none_or(ColumnInfo::is_writable))
            .collect();
        let names: Vec<String> = columns
            .iter()
            .zip(&written)
            .filter(|(_, written)| **written)
            .map(|(column, _)| dialect.quote_identifier(&column.name))
            .collect();
        if names.is_empty() {
            let default_row = dialect.insert_default_row(&table_sql)?;
            return Some(Self {
                default_row: Some(default_row),
                head: String::new(),
                table_sql,
                omitted: vec![0; written.len()],
                written,
                declared,
                writes_numbered: false,
                max_rows: 1,
                rows: Vec::new(),
                variables: Vec::new(),
                named: 0,
                bytes: 0,
                identity_on: false,
            });
        }
        let writes_numbered = declared
            .iter()
            .zip(&written)
            .any(|(info, written)| *written && info.as_ref().is_some_and(|info| info.is_auto_increment));
        let mut head = format!("INSERT INTO {table_sql} ({}) ", names.join(", "));
        if let Some(clause) = dialect.insert_overriding_clause().filter(|_| writes_numbered) {
            head.push_str(clause);
            head.push(' ');
        }
        head.push_str("VALUES");
        let max_rows = match one_row_per_insert {
            true => 1,
            false => dump.insert_rows(dialect).clamp(1, MAX_ROWS),
        };
        Some(Self {
            default_row: None,
            head,
            table_sql,
            omitted: vec![0; written.len()],
            written,
            declared,
            writes_numbered,
            max_rows,
            rows: Vec::new(),
            variables: Vec::new(),
            named: 0,
            bytes: 0,
            identity_on: false,
        })
    }

    pub(super) fn row(
        &mut self,
        dialect: &dyn SqlDialect,
        dump: &dyn DumpDialect,
        columns: &[ResultColumn],
        row: &[Value],
        out: &mut Vec<DumpStatement>,
    ) {
        if let Some(default_row) = &self.default_row {
            out.push(DumpStatement::new(default_row.clone()));
            return;
        }
        if self.rows.is_empty() {
            self.named = 0;
        }
        let mut values = Vec::with_capacity(columns.len());
        let mut variables: Vec<DumpVariable> = Vec::new();
        for (index, column) in columns.iter().enumerate() {
            if !self.written.get(index).copied().unwrap_or(false) {
                continue;
            }
            let declared = self.declared.get(index).and_then(Option::as_ref);
            // A row may move on to the next statement, so no other row takes its names.
            let name = format!("v{}", self.named + variables.len() + 1);
            let value = row
                .get(index)
                .map(|value| dump.value(dialect, value, column, declared, &name));
            values.push(match value {
                Some(Ok(value)) => {
                    variables.extend(value.variable);
                    value.sql
                }
                Some(Err(_)) => {
                    self.omitted[index] += 1;
                    "NULL".to_owned()
                }
                None => "NULL".to_owned(),
            });
        }
        // The commas and the parentheses, and the comma and line break between two rows.
        let bytes = values.iter().map(|value| value.len() + 2).sum::<usize>()
            + 2
            + variables.iter().map(DumpVariable::len).sum::<usize>();
        if !self.rows.is_empty() && self.head.len() + self.bytes + bytes > MAX_STATEMENT_BYTES {
            self.flush(dump, out);
        }
        self.rows.push(values);
        self.named += variables.len();
        self.variables.extend(variables);
        self.bytes += bytes;
        if self.rows.len() >= self.max_rows {
            self.flush(dump, out);
        }
    }

    /// The last statement, and the identity insert turned off.
    pub(super) fn finish(&mut self, dump: &dyn DumpDialect, out: &mut Vec<DumpStatement>) {
        self.flush(dump, out);
        if self.identity_on {
            self.identity_on = false;
            out.extend(dump.identity_insert(&self.table_sql, false).map(DumpStatement::new));
        }
    }

    /// The columns whose values went in as NULL for want of a literal,
    /// with how many each.
    pub(super) fn omitted<'a>(&'a self, columns: &'a [ResultColumn]) -> impl Iterator<Item = (&'a str, u64)> + 'a {
        columns
            .iter()
            .zip(&self.omitted)
            .filter(|(_, count)| **count > 0)
            .map(|(column, count)| (column.name.as_str(), *count))
    }

    fn flush(&mut self, dump: &dyn DumpDialect, out: &mut Vec<DumpStatement>) {
        if self.rows.is_empty() {
            return;
        }
        if self.writes_numbered && !self.identity_on {
            self.identity_on = true;
            out.extend(dump.identity_insert(&self.table_sql, true).map(DumpStatement::new));
        }
        out.push(dump.insert(&DumpInsert {
            head: &self.head,
            rows: &self.rows,
            variables: &self.variables,
        }));
        self.rows.clear();
        self.variables.clear();
        self.bytes = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::column::{ColumnInfo, ColumnType};
    use crate::dialect::{LiteralError, TestDialect};
    use crate::dump::DumpValue;

    #[derive(Debug)]
    struct Plain;
    impl DumpDialect for Plain {
        fn identity_insert(&self, table_sql: &str, on: bool) -> Option<String> {
            Some(format!("IDENTITY {table_sql} {on}"))
        }
    }

    fn text(name: &str) -> ResultColumn {
        ResultColumn::new(name, ColumnType::untyped_text("text"))
    }

    fn info(name: &str, generated: bool, numbered: bool) -> ColumnInfo {
        ColumnInfo {
            name: name.to_owned(),
            column_type: ColumnType::untyped_text("text"),
            nullable: true,
            primary_key: false,
            is_auto_increment: numbered,
            is_generated: generated,
            partition_scoped: false,
            default: crate::column::ColumnDefault::None,
            comment: None,
        }
    }

    /// `count` rows whose first value is `width` characters long. A format
    /// width past `u16::MAX` panics, so the padding is built by hand.
    fn rows(count: usize, width: usize) -> Vec<Vec<Value>> {
        (0..count)
            .map(|row| {
                let digits = row.to_string();
                let padded = format!("{}{digits}", "0".repeat(width.saturating_sub(digits.len())));
                vec![Value::Text(padded), Value::Text("x".to_owned())]
            })
            .collect()
    }

    fn run(batch: &mut InsertBatch, columns: &[ResultColumn], rows: &[Vec<Value>]) -> Vec<String> {
        let mut out = Vec::new();
        for row in rows {
            batch.row(&TestDialect::default(), &Plain, columns, row, &mut out);
        }
        batch.finish(&Plain, &mut out);
        out.into_iter().map(|statement| statement.sql).collect()
    }

    #[test]
    fn a_generated_column_is_left_out_and_rows_share_a_statement() {
        let columns = [text("a"), text("b")];
        let info = [info("a", false, false), info("b", true, false)];
        let mut batch = InsertBatch::new(&TestDialect::default(), &Plain, "t".to_owned(), &columns, &info, false)
            .expect("a column");

        let statements = run(&mut batch, &columns, &rows(3, 1));

        assert_eq!(statements.len(), 1, "{statements:?}");
        assert!(
            statements[0].starts_with("INSERT INTO t (\"a\") VALUES\n"),
            "{}",
            statements[0]
        );
        assert_eq!(statements[0].matches("),\n(").count(), 2, "{}", statements[0]);
    }

    #[test]
    fn a_statement_closes_at_the_size_limit_and_one_wide_row_still_goes() {
        let columns = [text("a"), text("b")];
        let mut batch =
            InsertBatch::new(&TestDialect::default(), &Plain, "t".to_owned(), &columns, &[], false).expect("a column");

        let statements = run(&mut batch, &columns, &rows(4, MAX_STATEMENT_BYTES / 3));

        assert_eq!(statements.len(), 2, "two rows fit a statement");
        let wide = run(
            &mut InsertBatch::new(&TestDialect::default(), &Plain, "t".to_owned(), &columns, &[], false)
                .expect("a column"),
            &columns,
            &rows(1, MAX_STATEMENT_BYTES * 2),
        );
        assert_eq!(wide.len(), 1);
    }

    #[derive(Debug)]
    struct InVariables;
    impl DumpDialect for InVariables {
        fn value(
            &self,
            _dialect: &dyn SqlDialect,
            _value: &Value,
            _column: &ResultColumn,
            _declared: Option<&ColumnInfo>,
            variable: &str,
        ) -> Result<DumpValue, LiteralError> {
            Ok(DumpValue {
                sql: variable.to_owned(),
                variable: Some(DumpVariable {
                    declaration: variable.to_owned(),
                    assignment: "x".repeat(MAX_STATEMENT_BYTES * 2 / 5),
                }),
            })
        }

        fn insert(&self, insert: &DumpInsert<'_>) -> DumpStatement {
            let names: Vec<&str> = insert
                .variables
                .iter()
                .map(|variable| variable.declaration.as_str())
                .collect();
            DumpStatement::new(names.join(","))
        }
    }

    #[test]
    fn a_row_that_moves_to_the_next_statement_keeps_its_variables_to_itself() {
        let columns = [text("a")];
        let mut batch = InsertBatch::new(
            &TestDialect::default(),
            &InVariables,
            "t".to_owned(),
            &columns,
            &[],
            false,
        )
        .expect("a column");
        let mut out = Vec::new();
        for row in rows(4, 1) {
            batch.row(&TestDialect::default(), &InVariables, &columns, &row, &mut out);
        }
        batch.finish(&InVariables, &mut out);

        let named: Vec<String> = out.into_iter().map(|statement| statement.sql).collect();
        assert_eq!(named, ["v1,v2", "v3,v4"]);
    }

    #[test]
    fn a_numbered_column_turns_the_identity_insert_on_for_the_table_and_off_after() {
        let columns = [text("id"), text("b")];
        let info = [info("id", false, true), info("b", false, false)];
        let mut batch =
            InsertBatch::new(&TestDialect::default(), &Plain, "t".to_owned(), &columns, &info, true).expect("a column");

        let statements = run(&mut batch, &columns, &rows(2, 1));

        assert_eq!(statements.first().map(String::as_str), Some("IDENTITY t true"));
        assert_eq!(statements.last().map(String::as_str), Some("IDENTITY t false"));
        assert_eq!(statements.len(), 4, "one row a statement: {statements:?}");
    }

    #[test]
    fn a_row_of_computed_columns_goes_in_as_defaults() {
        let columns = [text("n")];
        let info = [info("n", true, false)];
        let mut batch = InsertBatch::new(&TestDialect::default(), &Plain, "t".to_owned(), &columns, &info, false)
            .expect("a default row");

        let statements = run(&mut batch, &columns, &[vec![Value::Int(42)], vec![Value::Int(42)]]);

        assert_eq!(
            statements,
            ["INSERT INTO t DEFAULT VALUES", "INSERT INTO t DEFAULT VALUES"]
        );
    }

    #[test]
    fn an_empty_table_writes_nothing() {
        let columns = [text("id")];
        let info = [info("id", false, true)];
        let mut batch = InsertBatch::new(&TestDialect::default(), &Plain, "t".to_owned(), &columns, &info, false)
            .expect("a column");

        assert!(run(&mut batch, &columns, &[]).is_empty());
    }

    #[derive(Debug)]
    struct Block;
    impl DumpDialect for Block {
        fn value(
            &self,
            dialect: &dyn SqlDialect,
            value: &Value,
            column: &ResultColumn,
            _declared: Option<&ColumnInfo>,
            variable: &str,
        ) -> Result<DumpValue, LiteralError> {
            let literal = dialect.literal(value, &column.column_type)?;
            Ok(DumpValue {
                sql: variable.to_owned(),
                variable: Some(DumpVariable {
                    declaration: format!("{variable} text"),
                    assignment: format!("{variable} = {literal}"),
                }),
            })
        }

        fn insert_rows(&self, _dialect: &dyn SqlDialect) -> usize {
            2
        }

        fn insert(&self, insert: &DumpInsert<'_>) -> DumpStatement {
            let assignments: Vec<&str> = insert
                .variables
                .iter()
                .map(|variable| variable.assignment.as_str())
                .collect();
            let rows: Vec<String> = insert.rows.iter().map(|row| row.join(" ")).collect();
            DumpStatement::body(format!("{} | {}", assignments.join("; "), rows.join(", ")))
        }
    }

    #[test]
    fn a_dialect_builds_values_ahead_of_the_rows_that_name_them() {
        let columns = [text("a"), text("b")];
        let dialect = TestDialect::default();
        let mut batch = InsertBatch::new(&dialect, &Block, "t".to_owned(), &columns, &[], false).expect("a column");
        let mut out = Vec::new();

        for row in rows(3, 1) {
            batch.row(&dialect, &Block, &columns, &row, &mut out);
        }
        batch.finish(&Block, &mut out);

        let written: Vec<&str> = out.iter().map(|statement| statement.sql.as_str()).collect();
        assert_eq!(
            written,
            [
                "v1 = '0'; v2 = 'x'; v3 = '1'; v4 = 'x' | v1 v2, v3 v4",
                "v1 = '2'; v2 = 'x' | v1 v2"
            ]
        );
        assert!(out.iter().all(|statement| statement.body));
    }
}
