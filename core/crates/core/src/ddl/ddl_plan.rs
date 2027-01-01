use super::{BuildDdlError, DdlOperation, DdlPrecondition, TableChanges, TableRebuild};
use crate::app_sql::ends_in_line_comment;
use crate::foreign_key_mode::ForeignKeyMode;
use crate::meta::TableRef;
use crate::sql_syntax::SqlGrammar;
use crate::statement::{GuardedStatement, RowGuard, Statement, StatementBuilder};
use crate::write_batch::{WriteBatch, WriteKind};

/// The statements a structure change runs, in order, whether foreign
/// keys stay on while they do, and what the schema has to hold first.
#[derive(Debug, Clone, PartialEq)]
pub struct DdlPlan {
    pub statements: Vec<Statement>,
    /// How the write is wrapped: a database is created or dropped
    /// outside any transaction.
    pub kind: WriteKind,
    pub foreign_keys: ForeignKeyMode,
    pub precondition: Option<DdlPrecondition>,
    /// Set where the plan copies the table into a new one, which the
    /// review names before it runs.
    pub rebuild: Option<TableRebuild>,
}

impl DdlPlan {
    /// SQL the engine's DDL dialect wrote, with every name quoted by it
    /// and nothing to bind.
    pub fn from_sql(statements: impl IntoIterator<Item = String>) -> Self {
        Self {
            statements: statements
                .into_iter()
                .map(|sql| {
                    let mut builder = StatementBuilder::new();
                    builder.push_sql(&sql);
                    builder.finish()
                })
                .collect(),
            kind: WriteKind::SchemaChanges,
            foreign_keys: ForeignKeyMode::Enforced,
            precondition: None,
            rebuild: None,
        }
    }

    /// SQL that creates or drops a database, which PostgreSQL and SQL
    /// Server refuse inside a transaction.
    pub fn for_databases(statements: impl IntoIterator<Item = String>) -> Self {
        Self {
            kind: WriteKind::DatabaseChanges,
            ..Self::from_sql(statements)
        }
    }

    /// Shell calls with their values bound, as MongoDB runs them.
    pub fn from_statements(statements: Vec<Statement>) -> Self {
        Self {
            statements,
            kind: WriteKind::SchemaChanges,
            foreign_keys: ForeignKeyMode::Enforced,
            precondition: None,
            rebuild: None,
        }
    }

    /// The statements an engine wrote for a change to an existing table.
    /// A change that came to no statement would save as done while the
    /// table stayed as it was, so it is refused instead.
    pub fn for_changes(changes: &TableChanges, statements: Vec<String>) -> Result<Self, BuildDdlError> {
        match statements.is_empty() && !changes.is_empty() {
            true => Err(BuildDdlError::Unsupported(DdlOperation::AlterTable)),
            false => Ok(Self::from_sql(statements)),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.statements.is_empty()
    }

    pub fn len(&self) -> usize {
        self.statements.len()
    }

    pub fn sql(&self) -> Vec<&str> {
        self.statements.iter().map(Statement::sql).collect()
    }

    /// The plan as the user reads it before Save.
    pub fn preview(&self) -> String {
        script(self.script_statements().iter().map(String::as_str))
    }

    /// The statements of `preview`. Save runs `statements` instead: a
    /// rebuild that is copied and run elsewhere has to bring the
    /// transaction the app gives it.
    pub fn script_statements(&self) -> Vec<String> {
        super::script_statements(self)
    }

    /// Schema statements have no row count to prove. The precondition
    /// guards the first one, so the write counts it inside its
    /// transaction before anything runs, and a schema guard that fails
    /// always means the table changed after the plan read it.
    pub fn into_steps(self) -> Vec<GuardedStatement> {
        let mut steps: Vec<GuardedStatement> = self.statements.into_iter().map(GuardedStatement::unguarded).collect();
        if let (Some(first), Some(precondition)) = (steps.first_mut(), self.precondition) {
            first.guard = RowGuard::ProbeExactly {
                probe: precondition.probe,
                rows: precondition.rows,
            };
        }
        steps
    }

    /// `table` is the table as it is named before the plan runs.
    pub fn into_write_batch(self, table: TableRef) -> WriteBatch {
        let (kind, foreign_keys) = (self.kind, self.foreign_keys.clone());
        WriteBatch::new(kind, table, self.into_steps(), foreign_keys)
    }
}

/// Statements as the user reads them: each ended and set apart.
pub(crate) fn script<'a>(statements: impl IntoIterator<Item = &'a str>) -> String {
    statements
        .into_iter()
        .map(|statement| match statement.lines().all(|line| line.starts_with("--")) {
            true => statement.to_owned(),
            false => ended(statement),
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub(super) fn ended(statement: &str) -> String {
    // The text of a view as SQLite stored it can end in a comment, which would swallow the semicolon.
    if ends_in_line_comment(statement, SqlGrammar::Sqlite) {
        return format!("{statement}\n;");
    }
    match statement.ends_with(';') {
        // A PL/SQL block ends with its own semicolon, and only a line with a slash ends it in a script.
        true => format!("{statement}\n/"),
        false => format!("{statement};"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_becomes_an_unguarded_schema_write() {
        let plan = DdlPlan::from_sql(["ALTER TABLE t ADD COLUMN a text".to_owned(), "DROP INDEX i".to_owned()]);

        assert_eq!(plan.preview(), "ALTER TABLE t ADD COLUMN a text;\n\nDROP INDEX i;");
        let batch = plan.into_write_batch(TableRef::unqualified("t"));

        assert_eq!(batch.kind, WriteKind::SchemaChanges);
        assert!(batch.foreign_keys.is_enforced());
        assert!(batch.steps.iter().all(|step| step.statement.params().is_empty()));
        assert_eq!(batch.steps[1].statement.sql(), "DROP INDEX i");
    }

    #[test]
    fn a_comment_at_the_end_does_not_swallow_the_semicolon() {
        let read = script(["CREATE VIEW v AS SELECT 1 -- one", "DROP INDEX i", "-- DROP TABLE t;"]);

        assert_eq!(
            read,
            "CREATE VIEW v AS SELECT 1 -- one\n;\n\nDROP INDEX i;\n\n-- DROP TABLE t;"
        );
        assert_eq!(
            ended("CREATE VIEW v AS SELECT 1 -- x;"),
            "CREATE VIEW v AS SELECT 1 -- x;\n;"
        );
        assert_eq!(ended("BEGIN p('a--b'); END;"), "BEGIN p('a--b'); END;\n/");
    }

    #[test]
    fn the_precondition_guards_the_first_statement_only() {
        let mut builder = StatementBuilder::new();
        builder.push_sql("SELECT count(*) FROM sqlite_schema WHERE sql <> 'x'");
        let mut plan = DdlPlan::from_sql(["DROP TABLE t".to_owned(), "ALTER TABLE u RENAME TO t".to_owned()]);
        plan.precondition = Some(DdlPrecondition {
            probe: builder.finish(),
            rows: 0,
        });

        let steps = plan.into_steps();

        let Some((probe, rows)) = steps[0].guard.probe() else {
            panic!("the first step is unguarded: {:?}", steps[0].guard);
        };
        assert_eq!(
            (probe.sql(), rows),
            ("SELECT count(*) FROM sqlite_schema WHERE sql <> 'x'", 0)
        );
        assert_eq!(steps[1].guard, RowGuard::None);
    }

    #[test]
    fn a_change_that_wrote_nothing_is_refused() {
        let renamed = TableChanges {
            renamed_table: Some("u".to_owned()),
            ..TableChanges::default()
        };

        assert_eq!(
            DdlPlan::for_changes(&renamed, Vec::new()),
            Err(BuildDdlError::Unsupported(DdlOperation::AlterTable))
        );
        assert!(DdlPlan::for_changes(&TableChanges::default(), Vec::new()).is_ok_and(|plan| plan.is_empty()));
        assert_eq!(
            DdlPlan::for_changes(&renamed, vec!["ALTER TABLE t RENAME TO u".to_owned()]).map(|plan| plan.len()),
            Ok(1)
        );
    }
}
