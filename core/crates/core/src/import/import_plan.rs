use std::ops::Range;

use crate::column::ColumnInfo;
use crate::dialect::{InsertConflict, SqlDialect};
use crate::dml::{BuildSqlError, build_insert, build_insert_with, build_multi_row_insert, build_multi_row_insert_with};
use crate::edit::{CellInput, read_cell};
use crate::meta::TableRef;
use crate::save::{insert_step, recorded};
use crate::statement::StatementBuilder;
use crate::value::Value;
use crate::{ForeignKeyMode, WriteBatch, WriteKind};

use super::ImportColumn;

/// The write that lands a file's rows in a table.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportPlan {
    /// One batch, so the engine runs it in one transaction where it has
    /// one and a file either lands whole or not at all.
    pub batch: WriteBatch,
    /// The rows each step writes, as indexes into the rows planned, so a
    /// failed step can be told as the lines of the file it held.
    pub step_rows: Vec<Range<usize>>,
}

/// The rows as multi-row INSERTs, each within what the engine takes in
/// one statement. Consecutive rows that write the same columns share a
/// statement; a row whose fields left a different set of columns to the
/// server starts a new one.
///
/// Steps are guarded as a grid insert is: an INSERT has no row it could
/// have missed, and SQL Server counts trigger rows in its own, so only
/// an engine that skips a taken key checks the count. An engine that
/// replaces a taken key writes a row per step, each after a probe for
/// its key. A NULL the file held is one the import read (`read_cell`).
pub fn plan_import(
    dialect: &dyn SqlDialect,
    table: &TableRef,
    columns: &[ImportColumn],
    rows: Vec<Vec<CellInput>>,
) -> Result<ImportPlan, BuildSqlError> {
    let limits = dialect.insert_batch_limits();
    // A keyless table under ReplacedWhenKeyed needs no probe, so it batches like Refused.
    let has_key = columns.iter().any(|column| column.info.primary_key);
    let rows_per_step = match dialect.capabilities().insert_conflict {
        InsertConflict::Replaced => 1,
        InsertConflict::ReplacedWhenKeyed if has_key => 1,
        InsertConflict::Refused | InsertConflict::Skipped | InsertConflict::ReplacedWhenKeyed => limits.rows,
    };
    let infos: Vec<ColumnInfo> = columns.iter().map(|column| column.info.clone()).collect();
    let mut steps = Vec::new();
    let mut step_rows = Vec::new();
    let mut rows = rows
        .into_iter()
        .map(|cells| read_cells(cells, &infos, dialect))
        .enumerate()
        .peekable();
    while let Some((first, cells)) = rows.next() {
        let shape = written_columns(&infos, &cells);
        let width = shape.iter().filter(|written| **written).count();
        if width == 0 {
            // Nothing but defaults has no VALUES list to share.
            let statement = recorded(dialect, build_insert(dialect, table, &infos, &cells)?, || {
                build_insert_with(StatementBuilder::record(), dialect, table, &infos, &cells)
            })?;
            steps.push(insert_step(
                dialect,
                table,
                infos.iter().zip(cells.iter().map(CellInput::value)),
                statement,
            )?);
            step_rows.push(first..first + 1);
            continue;
        }
        let mut bytes = row_bytes(&cells);
        // The guard probes by key, and a key column the file leaves out is not in `written`, so keep this row's
        // full cells for it. A keyed group holds one row; a batched group's guard ignores the row.
        let guard_cells = cells.clone();
        let mut group = vec![written_values(cells, &shape)];
        while let Some((_, next)) = rows.peek() {
            let size = row_bytes(next);
            let fits = group.len() < rows_per_step
                && (group.len() + 1) * width <= limits.params
                && bytes + size <= limits.value_bytes
                && written_columns(&infos, next) == shape;
            if !fits {
                break;
            }
            bytes += size;
            if let Some((_, next)) = rows.next() {
                group.push(written_values(next, &shape));
            }
        }
        let count = group.len();
        let written: Vec<&ColumnInfo> = infos
            .iter()
            .zip(&shape)
            .filter_map(|(column, written)| written.then_some(column))
            .collect();
        // StarRocks inlines values into the text, so keep the bound form for history and the log; every other
        // dialect binds, so the sent text is the recorded text and no clone is made.
        let statement = match dialect.inlines_values() {
            true => {
                let sent = build_multi_row_insert(dialect, table, &written, group.clone())?;
                let bound = build_multi_row_insert_with(StatementBuilder::record(), dialect, table, &written, group)?;
                sent.with_record(bound.into_parts().0)
            }
            false => build_multi_row_insert(dialect, table, &written, group)?,
        };
        steps.push(insert_step(
            dialect,
            table,
            infos.iter().zip(guard_cells.iter().map(CellInput::value)),
            statement,
        )?);
        step_rows.push(first..first + count);
    }
    Ok(ImportPlan {
        batch: WriteBatch::new(WriteKind::RowChanges, table.clone(), steps, ForeignKeyMode::Enforced),
        step_rows,
    })
}

fn read_cells(cells: Vec<CellInput>, columns: &[ColumnInfo], dialect: &dyn SqlDialect) -> Vec<CellInput> {
    cells
        .into_iter()
        .enumerate()
        .map(|(index, cell)| match (cell, columns.get(index)) {
            (CellInput::Value(value), Some(column)) => read_cell(value, column, dialect),
            (cell, _) => cell,
        })
        .collect()
}

/// Which columns a row writes: every one it has a value for that the
/// server does not compute.
fn written_columns(columns: &[ColumnInfo], cells: &[CellInput]) -> Vec<bool> {
    columns
        .iter()
        .zip(cells)
        .map(|(column, cell)| !column.is_generated && cell.value().is_some())
        .collect()
}

fn written_values(cells: Vec<CellInput>, shape: &[bool]) -> Vec<Value> {
    cells
        .into_iter()
        .zip(shape)
        .filter_map(|(cell, written)| match (cell, written) {
            (CellInput::Value(value), true) => Some(value),
            _ => None,
        })
        .collect()
}

/// About how much of a statement a row's values take, as text.
fn row_bytes(cells: &[CellInput]) -> usize {
    cells.iter().filter_map(CellInput::value).map(value_bytes).sum()
}

fn value_bytes(value: &Value) -> usize {
    match value {
        Value::Text(text) => text.len(),
        // Engines that take bytes as text take them as hex.
        Value::Bytes(bytes) => bytes.len() * 2,
        Value::Json(json) => json.as_str().len(),
        Value::Other(other) => other.text.len(),
        Value::Array(values) => values.iter().map(value_bytes).sum::<usize>() + 2,
        _ => 16,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::column::{ColumnDefault, ColumnKind, ColumnType, IntegerKind, IntegerWidth, ReadForm, TextLength};
    use crate::dialect::{InsertBatchLimits, TestDialect};

    fn column(name: &str, kind: ColumnKind) -> ImportColumn {
        ImportColumn {
            info: ColumnInfo {
                name: name.to_owned(),
                column_type: ColumnType {
                    name: "t".to_owned(),
                    kind,
                    catalog: None,
                    dynamic_storage: false,
                    read_form: ReadForm::Native,
                },
                nullable: true,
                primary_key: false,
                is_auto_increment: false,
                is_generated: false,
                partition_scoped: false,
                default: ColumnDefault::None,
                comment: None,
            },
            server_filled: false,
        }
    }

    fn columns() -> Vec<ImportColumn> {
        vec![
            column(
                "id",
                ColumnKind::Integer(IntegerKind {
                    width: IntegerWidth::W64,
                    signed: true,
                }),
            ),
            column(
                "name",
                ColumnKind::Text {
                    length: TextLength::Unbounded,
                },
            ),
        ]
    }

    fn row(id: i64, name: &str) -> Vec<CellInput> {
        vec![
            CellInput::Value(Value::Int(id)),
            CellInput::Value(Value::Text(name.to_owned())),
        ]
    }

    fn table() -> TableRef {
        TableRef::new(Some("public".to_owned()), "people")
    }

    #[test]
    fn rows_that_write_the_same_columns_share_one_statement() {
        let plan = plan_import(
            &TestDialect::default(),
            &table(),
            &columns(),
            vec![row(1, "ada"), row(2, "grace")],
        )
        .expect("the plan");

        assert_eq!(plan.batch.steps.len(), 1);
        assert_eq!(
            plan.batch.steps[0].statement.sql(),
            r#"INSERT INTO "public"."people" ("id", "name") VALUES ($1, $2), ($3, $4)"#
        );
        assert_eq!(
            plan.batch.steps[0]
                .statement
                .params()
                .iter()
                .map(|param| param.value().clone())
                .collect::<Vec<_>>(),
            vec![
                Value::Int(1),
                Value::Text("ada".to_owned()),
                Value::Int(2),
                Value::Text("grace".to_owned()),
            ]
        );
        assert_eq!(plan.step_rows, vec![0..2]);
    }

    #[test]
    fn an_engine_that_replaces_a_taken_key_imports_a_row_per_probed_step() {
        let dialect = TestDialect::default().with_insert_conflict(InsertConflict::Replaced);
        let mut columns = columns();
        columns[0].info.primary_key = true;

        let plan = plan_import(&dialect, &table(), &columns, vec![row(1, "ada"), row(2, "grace")]).expect("the plan");

        assert_eq!(plan.step_rows, vec![0..1, 1..2]);
        let probes: Vec<_> = plan
            .batch
            .steps
            .iter()
            .map(|step| {
                step.guard
                    .probe()
                    .map(|(probe, rows)| (probe.params()[0].value().clone(), rows))
            })
            .collect();
        assert_eq!(probes, vec![Some((Value::Int(1), 0)), Some((Value::Int(2), 0))]);
    }

    #[test]
    fn replaced_when_keyed_probes_a_keyed_import_and_batches_a_keyless_one() {
        let dialect = TestDialect::default().with_insert_conflict(InsertConflict::ReplacedWhenKeyed);

        // A keyed table probes each row, even two rows of one file that share a key.
        let mut keyed = columns();
        keyed[0].info.primary_key = true;
        let probed = plan_import(&dialect, &table(), &keyed, vec![row(1, "ada"), row(1, "grace")]).expect("keyed");
        assert_eq!(probed.step_rows, vec![0..1, 1..2]);
        let keys: Vec<_> = probed
            .batch
            .steps
            .iter()
            .map(|step| {
                step.guard
                    .probe()
                    .map(|(probe, rows)| (probe.params()[0].value().clone(), rows))
            })
            .collect();
        assert_eq!(keys, vec![Some((Value::Int(1), 0)), Some((Value::Int(1), 0))]);

        // A keyless table has no key to collide, so several rows share one unguarded statement.
        let batched =
            plan_import(&dialect, &table(), &columns(), vec![row(1, "ada"), row(2, "grace")]).expect("keyless");
        assert_eq!(batched.batch.steps.len(), 1);
        assert!(batched.batch.steps[0].guard.probe().is_none());
        assert_eq!(batched.step_rows, vec![0..2]);
    }

    fn text(name: &str) -> ImportColumn {
        column(
            name,
            ColumnKind::Text {
                length: TextLength::Unbounded,
            },
        )
    }

    fn integer(name: &str) -> ImportColumn {
        column(
            name,
            ColumnKind::Integer(IntegerKind {
                width: IntegerWidth::W64,
                signed: true,
            }),
        )
    }

    #[test]
    fn replaced_when_keyed_probes_a_key_column_the_file_leaves_out_by_its_default() {
        let dialect = TestDialect::default().with_insert_conflict(InsertConflict::ReplacedWhenKeyed);
        let mut columns = vec![text("region"), text("name")];
        columns[0].info.primary_key = true;
        columns[0].info.default = ColumnDefault::Literal(Value::Text("eu".to_owned()));

        // The file writes only name; region is the key and falls to its default, so both rows probe the same key.
        let plan = plan_import(
            &dialect,
            &table(),
            &columns,
            vec![
                vec![CellInput::Default, CellInput::Value(Value::Text("ada".to_owned()))],
                vec![CellInput::Default, CellInput::Value(Value::Text("grace".to_owned()))],
            ],
        )
        .expect("the plan");

        assert_eq!(plan.step_rows, vec![0..1, 1..2]);
        let keys: Vec<_> = plan
            .batch
            .steps
            .iter()
            .map(|step| {
                step.guard
                    .probe()
                    .map(|(probe, rows)| (probe.params()[0].value().clone(), rows))
            })
            .collect();
        assert_eq!(
            keys,
            vec![
                Some((Value::Text("eu".to_owned()), 0)),
                Some((Value::Text("eu".to_owned()), 0)),
            ]
        );
    }

    #[test]
    fn replaced_when_keyed_probes_the_whole_key_when_the_file_writes_part_of_it() {
        let dialect = TestDialect::default().with_insert_conflict(InsertConflict::ReplacedWhenKeyed);
        let mut columns = vec![text("region"), integer("id"), text("name")];
        columns[0].info.primary_key = true;
        columns[0].info.default = ColumnDefault::Literal(Value::Text("eu".to_owned()));
        columns[1].info.primary_key = true;

        // The file writes id and name, not region; the probe is the whole key, region default and id.
        let plan = plan_import(
            &dialect,
            &table(),
            &columns,
            vec![vec![
                CellInput::Default,
                CellInput::Value(Value::Int(7)),
                CellInput::Value(Value::Text("ada".to_owned())),
            ]],
        )
        .expect("the plan");

        let (probe, rows) = plan.batch.steps[0].guard.probe().expect("a probe");
        let values: Vec<_> = probe.params().iter().map(|param| param.value().clone()).collect();
        assert_eq!(values, vec![Value::Text("eu".to_owned()), Value::Int(7)]);
        assert_eq!(rows, 0);
    }

    #[test]
    fn replaced_when_keyed_skips_the_probe_for_an_auto_increment_key_the_file_leaves_out() {
        let dialect = TestDialect::default().with_insert_conflict(InsertConflict::ReplacedWhenKeyed);
        let mut columns = vec![integer("id"), text("region")];
        columns[0].info.primary_key = true;
        columns[0].info.is_auto_increment = true;
        columns[1].info.primary_key = true;

        // The file writes region, not the auto-increment id; the server fills it, so the row is not probed.
        let plan = plan_import(
            &dialect,
            &table(),
            &columns,
            vec![vec![CellInput::Default, CellInput::Value(Value::Text("us".to_owned()))]],
        )
        .expect("the plan");

        assert!(plan.batch.steps[0].guard.probe().is_none());
    }

    #[test]
    fn a_statement_stops_at_the_engines_row_and_parameter_limits() {
        let rows = (0..2_500).map(|id| row(id, "x")).collect();
        let by_rows = plan_import(&TestDialect::default(), &table(), &columns(), rows).expect("the plan");
        let narrow = TestDialect::default().with_insert_limits(InsertBatchLimits {
            params: 5,
            ..InsertBatchLimits::DEFAULT
        });
        let by_params =
            plan_import(&narrow, &table(), &columns(), (0..5).map(|id| row(id, "x")).collect()).expect("the plan");

        assert_eq!(by_rows.step_rows, vec![0..1_000, 1_000..2_000, 2_000..2_500]);
        assert_eq!(by_params.step_rows, vec![0..2, 2..4, 4..5]);
        assert!(
            by_params
                .batch
                .steps
                .iter()
                .all(|step| step.statement.params().len() <= 5),
            "a statement bound more than the engine takes"
        );
    }

    #[test]
    fn a_statement_stops_before_its_values_outgrow_the_byte_budget() {
        let dialect = TestDialect::default().with_insert_limits(InsertBatchLimits {
            value_bytes: 100,
            ..InsertBatchLimits::DEFAULT
        });
        let long = "x".repeat(60);

        let plan = plan_import(
            &dialect,
            &table(),
            &columns(),
            vec![row(1, &long), row(2, &long), row(3, "short")],
        )
        .expect("the plan");

        assert_eq!(plan.step_rows, vec![0..1, 1..3]);
    }

    #[test]
    fn a_row_that_leaves_a_column_to_the_server_starts_a_statement() {
        let defaulted = vec![CellInput::Value(Value::Int(3)), CellInput::Default];

        let plan = plan_import(
            &TestDialect::default(),
            &table(),
            &columns(),
            vec![row(1, "ada"), defaulted, row(4, "alan")],
        )
        .expect("the plan");

        assert_eq!(plan.step_rows, vec![0..1, 1..2, 2..3]);
        assert_eq!(
            plan.batch.steps[1].statement.sql(),
            r#"INSERT INTO "public"."people" ("id") VALUES ($1)"#
        );
    }

    #[test]
    fn a_row_of_nothing_but_defaults_is_a_default_row_insert() {
        let plan = plan_import(
            &TestDialect::default(),
            &table(),
            &columns(),
            vec![vec![CellInput::Default, CellInput::Default]],
        )
        .expect("the plan");

        assert_eq!(
            plan.batch.steps[0].statement.sql(),
            r#"INSERT INTO "public"."people" DEFAULT VALUES"#
        );
    }

    #[test]
    fn a_null_the_file_held_is_left_to_a_default_where_a_missing_value_reads_as_null() {
        let mut columns = columns();
        columns[1].info.default =
            ColumnDefault::Expression(crate::column::SqlExpression::from_catalog_text("$$REMOVE"));
        let null_name = || vec![CellInput::Value(Value::Int(1)), CellInput::Value(Value::Null)];
        let plan =
            |dialect: &TestDialect| plan_import(dialect, &table(), &columns, vec![null_name()]).expect("the plan");

        let documents = plan(&TestDialect::default().reading_missing_as_null());
        let rows = plan(&TestDialect::default());

        assert_eq!(
            documents.batch.steps[0].statement.sql(),
            r#"INSERT INTO "public"."people" ("id") VALUES ($1)"#
        );
        assert_eq!(
            rows.batch.steps[0].statement.sql(),
            r#"INSERT INTO "public"."people" ("id", "name") VALUES ($1, $2)"#
        );
        assert_eq!(rows.batch.steps[0].statement.params()[1].value(), &Value::Null);
    }

    #[test]
    fn a_generated_column_is_never_written() {
        let mut columns = columns();
        columns[1].info.is_generated = true;

        let plan = plan_import(&TestDialect::default(), &table(), &columns, vec![row(1, "ada")]).expect("the plan");

        assert_eq!(
            plan.batch.steps[0].statement.sql(),
            r#"INSERT INTO "public"."people" ("id") VALUES ($1)"#
        );
    }

    #[test]
    fn an_inlining_import_sends_the_values_but_records_the_bound_form() {
        let dialect = TestDialect::exact().inlining();
        let plan = plan_import(&dialect, &table(), &columns(), vec![row(1, "ada"), row(2, "bob")]).expect("the plan");

        for step in &plan.batch.steps {
            assert!(step.statement.params().is_empty());
            let recorded = step.statement.record_sql();
            assert_ne!(recorded, step.statement.sql(), "{recorded}");
            assert!(recorded.contains('$'), "{recorded}");
        }
        // The sent text holds the values; the recorded text holds none, so no cell value reaches history.
        let sent: String = plan
            .batch
            .steps
            .iter()
            .map(|step| step.statement.sql().to_owned())
            .collect();
        let recorded: String = plan
            .batch
            .steps
            .iter()
            .map(|step| step.statement.record_sql().to_owned())
            .collect();
        assert!(sent.contains("ada") && sent.contains("bob"), "{sent}");
        assert!(!recorded.contains("ada") && !recorded.contains("bob"), "{recorded}");
    }
}
