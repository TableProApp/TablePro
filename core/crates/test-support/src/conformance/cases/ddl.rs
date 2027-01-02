//! Structure changes planned through the connection's own DDL dialect
//! and run as the structure tab runs them, then read back through
//! `fetch_table_definition`. Emptying a table and creating and dropping
//! a schema or database go through the plans the sidebar uses.

use tablepro_core::column::ColumnDefault;
use tablepro_core::ddl::{
    BuildDdlError, ColumnDefinition, DatabaseDraft, DdlDialect, DdlOperation, DdlPlan, DraftColumn, DraftType,
    DropDatabaseOptions, DropSchemaOptions, DropTableOptions, KeyspaceReplication, Permission, RefusalReason,
    SchemaDraft, TableDefinition, TableDraft, TruncateTableOptions, catalog_capabilities, diff_table,
    plan_create_database, plan_create_schema, plan_drop_database, plan_drop_schema, plan_truncate_table,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{IndexInfo, IndexKey, ObjectKind, ObjectScope, SchemaInfo};
use tablepro_core::schema_diff::{SchemaDiffOptions, SchemaSide, diff_schemas, plan_schema_sync};
use tablepro_core::value::Value;
use tablepro_core::{
    Connection, DriverError, ForeignKeyInfo, ForeignKeyMode, RowLimit, TableRef, WriteAtomicity, WriteBatch, WriteKind,
    WriteReport,
};

use crate::conformance::support::{
    CALL_DEADLINE, apply, connect, count, create_scratch_table, expect, insert_sql, statement, unexpected, unique,
    within, writable,
};
use crate::conformance::{ConformanceDdlEngine, ConformanceFailure};

const APPLY_CASE: &str = "ddl_plans_apply_and_read_back";
const FAILED_CASE: &str = "failed_ddl_batch_outcome_matches_ddl_atomicity";
const SCRIPT_CASE: &str = "create_table_script_recreates_the_table";
const ROWS_CASE: &str = "structure_changes_keep_rows_and_indexes";
const INDEX_CASE: &str = "index_statement_recreates_the_index";
const SYNC_CASE: &str = "a_schema_sync_undoes_drift";
const TRUNCATE_CASE: &str = "truncate_empties_the_table_and_keeps_it";
const SCHEMA_CASE: &str = "created_schema_is_listed_until_dropped";
const DATABASE_CASE: &str = "created_database_is_listed_until_dropped";

/// Case 1: each structure change the engine offers applies and reads
/// back as drafted, and each one it refuses is refused by the plan
/// with a reason, never sent.
pub async fn ddl_plans_apply_and_read_back<E: ConformanceDdlEngine>(engine: E) -> Result<(), ConformanceFailure> {
    let case = APPLY_CASE;
    let connection = connect(case, &engine, writable()).await?;
    let dialect = connection.dialect();
    let ddl = ddl_of(case, dialect.as_ref())?;
    let parent = engine.scratch_table(&unique("ddl_parent"));
    let child = engine.scratch_table(&unique("ddl_child"));

    create(
        case,
        &engine,
        connection.as_ref(),
        ddl,
        &parent_draft(case, &engine, dialect.as_ref(), ddl, &parent)?,
    )
    .await?;
    create(case, &engine, connection.as_ref(), ddl, &child_draft(&engine, &child)).await?;
    let mut table = definition(connection.as_ref(), &parent).await?;
    matches_draft(
        case,
        "create",
        ddl,
        &table,
        &parent_draft(case, &engine, dialect.as_ref(), ddl, &parent)?,
    )?;

    let step = Step {
        case,
        connection: connection.as_ref(),
        ddl,
    };
    let remark = step.change_columns(&mut table, engine.text_type()).await?;
    step.index_label(&mut table, &parent).await?;
    step.reference_the_key(&mut table, &parent, &child).await?;

    let permission = column_permission(ddl, &table, remark, |permissions| permissions.drop);
    step.apply(&mut table, "drop column", permission, |draft| {
        draft.columns.retain(|column| column.name != remark)
    })
    .await?;

    let parent = step.rename_table(&mut table, parent).await?;
    step.drop_tables(&child, &parent).await?;
    connection.close().await?;
    Ok(())
}

/// Case 2: a batch of two plans whose second statement the server
/// rejects leaves what the engine's DDL atomicity promises: nothing on
/// an engine whose schema changes are transactional, the first plan on
/// one that applies them statement by statement.
pub async fn failed_ddl_batch_outcome_matches_ddl_atomicity<E: ConformanceDdlEngine>(
    engine: E,
) -> Result<(), ConformanceFailure> {
    let case = FAILED_CASE;
    let connection = connect(case, &engine, writable()).await?;
    let dialect = connection.dialect();
    let ddl = ddl_of(case, dialect.as_ref())?;
    let atomicity = ddl.ddl_writes(E::driver().capabilities().ddl_writes);
    let parent = engine.scratch_table(&unique("ddl_failed"));
    create(
        case,
        &engine,
        connection.as_ref(),
        ddl,
        &parent_draft(case, &engine, dialect.as_ref(), ddl, &parent)?,
    )
    .await?;
    let original = definition(connection.as_ref(), &parent).await?;
    let text = || DraftType::Typed(engine.text_type().to_owned());

    let mut draft = TableDraft::from_definition(&original);
    draft.columns.push(DraftColumn::new("c1", text()));
    let first = ddl
        .plan_alter_table(&original, &diff_table(&original, &draft))
        .map_err(|error| planned(case, "add c1", error))?;
    // Planned against a definition that lacks `label`, so the server
    // refuses to add a column the table already has.
    let mut stale = original.clone();
    stale.columns.retain(|column| column.name() != "label");
    let mut again = TableDraft::from_definition(&stale);
    again.columns.push(DraftColumn::new("label", text()));
    let second = ddl
        .plan_alter_table(&stale, &diff_table(&stale, &again))
        .map_err(|error| planned(case, "add label again", error))?;
    expect(case, first.len() == 1 && second.len() == 1, || {
        format!(
            "each plan should be one statement: {:?} and {:?}",
            first.sql(),
            second.sql()
        )
    })?;

    let steps = first.into_steps().into_iter().chain(second.into_steps()).collect();
    let batch = WriteBatch::new(
        WriteKind::SchemaChanges,
        parent.clone(),
        steps,
        ForeignKeyMode::Enforced,
    );
    let outcome = connection.write_batch(&batch, within(CALL_DEADLINE)).await;
    let first_kept = match (atomicity, &outcome) {
        (WriteAtomicity::Transactional, Err(DriverError::RolledBack { statement_index: 1, .. })) => false,
        (WriteAtomicity::StatementByStatement, Err(DriverError::PartiallyApplied { applied: 1, .. })) => true,
        _ => {
            return Err(unexpected(
                case,
                format!("a {atomicity:?} engine answered a schema batch failing at statement 1 with {outcome:?}"),
            ));
        }
    };
    let after = definition(connection.as_ref(), &parent).await?;
    let has_c1 = after.column("c1").is_some();
    expect(case, has_c1 == first_kept, || {
        format!(
            "c1 is {} after the failed batch",
            if has_c1 { "present" } else { "absent" }
        )
    })?;
    drop_table(case, connection.as_ref(), ddl, &parent).await?;
    connection.close().await?;
    Ok(())
}

/// Case 3: the script for a table, run after the table is dropped,
/// recreates its columns and its index keys as they were.
pub async fn create_table_script_recreates_the_table<E: ConformanceDdlEngine>(
    engine: E,
) -> Result<(), ConformanceFailure> {
    let case = SCRIPT_CASE;
    let connection = connect(case, &engine, writable()).await?;
    let dialect = connection.dialect();
    let ddl = ddl_of(case, dialect.as_ref())?;
    let parent = engine.scratch_table(&unique("ddl_script"));
    create(
        case,
        &engine,
        connection.as_ref(),
        ddl,
        &parent_draft(case, &engine, dialect.as_ref(), ddl, &parent)?,
    )
    .await?;
    let mut table = definition(connection.as_ref(), &parent).await?;
    if ddl.capabilities().create_index {
        let index = IndexInfo {
            schema: None,
            name: format!("{}_label", parent.name),
            keys: vec![IndexKey::Column {
                name: "label".to_owned(),
                descending: ddl.capabilities().descending_index_keys,
            }],
            unique: false,
            primary: false,
            predicate: None,
            definition: None,
            constraint: None,
        };
        let step = Step {
            case,
            connection: connection.as_ref(),
            ddl,
        };
        step.apply(&mut table, "create index", Permission::Allowed, |draft| {
            draft.indexes.push(index)
        })
        .await?;
    }

    let script = ddl
        .create_table_script(&table)
        .map_err(|error| planned(case, "create table script", error))?;
    drop_table(case, connection.as_ref(), ddl, &parent).await?;
    run(connection.as_ref(), &parent, script).await?;
    let recreated = definition(connection.as_ref(), &parent).await?;

    let shape =
        |definition: &TableDefinition| -> Vec<ColumnShape> { definition.columns.iter().map(ColumnShape::of).collect() };
    let (before, after) = (shape(&table), shape(&recreated));
    expect(case, before == after, || {
        format!("the columns were {before:#?} and came back {after:#?}")
    })?;
    let (before, after) = (secondary_indexes(&table), secondary_indexes(&recreated));
    expect(case, before == after, || {
        format!("the indexes were {before:?} and came back {after:?}")
    })?;
    drop_table(case, connection.as_ref(), ddl, &parent).await?;
    connection.close().await?;
    Ok(())
}

/// Case 4: a table's rows and indexes come through the column changes
/// the engine offers. SQLite makes these by rebuilding the table, which
/// copies every row and makes every index again.
pub async fn structure_changes_keep_rows_and_indexes<E: ConformanceDdlEngine>(
    engine: E,
) -> Result<(), ConformanceFailure> {
    let case = ROWS_CASE;
    let connection = connect(case, &engine, writable()).await?;
    let dialect = connection.dialect();
    let ddl = ddl_of(case, dialect.as_ref())?;
    let parent = engine.scratch_table(&unique("ddl_rows"));
    create(
        case,
        &engine,
        connection.as_ref(),
        ddl,
        &parent_draft(case, &engine, dialect.as_ref(), ddl, &parent)?,
    )
    .await?;
    let mut table = definition(connection.as_ref(), &parent).await?;
    let step = Step {
        case,
        connection: connection.as_ref(),
        ddl,
    };
    let index = IndexInfo {
        schema: None,
        name: format!("{}_label", parent.name),
        keys: vec![IndexKey::Column {
            name: "label".to_owned(),
            descending: false,
        }],
        unique: false,
        primary: false,
        predicate: None,
        definition: None,
        constraint: None,
    };
    let permission = table_permission(ddl.table_capabilities(&table).create_index);
    step.apply(&mut table, "create index", permission, |draft| {
        draft.indexes.push(index)
    })
    .await?;
    let labels = ["first", "second", "third"];
    let inserts = (1..)
        .zip(labels)
        .map(|(id, label)| insert_sql(dialect.as_ref(), &parent, id, label))
        .collect();
    apply(connection.as_ref(), &parent, WriteKind::RowChanges, inserts).await?;
    let indexes = secondary_indexes(&table);

    let permission = column_permission(ddl, &table, "label", |permissions| permissions.alter_default);
    step.apply(&mut table, "change default", permission, |draft| {
        edit_column(draft, "label", |column| {
            column.default = ColumnDefault::Literal(Value::Text("none".to_owned()));
        })
    })
    .await?;
    // `created_at` took its default on every row, so none is NULL.
    let permission = column_permission(ddl, &table, "created_at", |permissions| permissions.alter_nullability);
    step.apply(&mut table, "change nullability", permission, |draft| {
        edit_column(draft, "created_at", |column| column.nullable = false)
    })
    .await?;

    let rows = count(connection.as_ref(), &parent).await?;
    expect(case, rows == 3, || format!("{rows} rows are left of 3"))?;
    // Sorted here: CQL orders by a column only within one partition.
    let sql = format!(
        "SELECT {}, {} FROM {}",
        dialect.quote_identifier("id"),
        dialect.quote_identifier("label"),
        dialect.qualify(&parent),
    );
    let mut read = connection
        .query_bound(&statement(&sql), RowLimit::EDITOR_DEFAULT, within(CALL_DEADLINE))
        .await?
        .rows;
    read.sort_by_key(|row| row.first().and_then(Value::as_exact_u64));
    let read: Vec<Vec<Value>> = read.into_iter().map(|row| row.into_iter().skip(1).collect()).collect();
    let expected: Vec<Vec<Value>> = labels
        .iter()
        .map(|label| vec![Value::Text((*label).to_owned())])
        .collect();
    expect(case, read == expected, || format!("the labels read back as {read:?}"))?;
    let after = secondary_indexes(&table);
    expect(case, after == indexes, || {
        format!("the indexes were {indexes:?} and are {after:?}")
    })?;
    drop_table(case, connection.as_ref(), ddl, &parent).await?;
    connection.close().await?;
    Ok(())
}

// Case 5: an index's statement, run after the index is dropped, makes the same index again.
pub async fn index_statement_recreates_the_index<E: ConformanceDdlEngine>(engine: E) -> Result<(), ConformanceFailure> {
    let case = INDEX_CASE;
    let connection = connect(case, &engine, writable()).await?;
    let dialect = connection.dialect();
    let ddl = ddl_of(case, dialect.as_ref())?;
    let parent = engine.scratch_table(&unique("ddl_index"));
    create(
        case,
        &engine,
        connection.as_ref(),
        ddl,
        &parent_draft(case, &engine, dialect.as_ref(), ddl, &parent)?,
    )
    .await?;
    let mut table = definition(connection.as_ref(), &parent).await?;
    let capabilities = *ddl.capabilities();
    if capabilities.create_index && capabilities.drop_index {
        let name = format!("{}_label", parent.name);
        let step = Step {
            case,
            connection: connection.as_ref(),
            ddl,
        };
        step.apply(&mut table, "create index", Permission::Allowed, |draft| {
            draft.indexes.push(IndexInfo {
                schema: None,
                name: name.clone(),
                keys: vec![IndexKey::Column {
                    name: "label".to_owned(),
                    descending: capabilities.descending_index_keys,
                }],
                unique: false,
                primary: false,
                predicate: None,
                definition: None,
                constraint: None,
            });
        })
        .await?;
        let made = named_index(case, &table, &name)?;
        let statement = made
            .definition
            .clone()
            .ok_or_else(|| unexpected(case, format!("index {name} reads with no statement: {made:?}")))?;
        step.apply(&mut table, "drop index", Permission::Allowed, |draft| {
            draft.indexes.retain(|index| index.name != name);
        })
        .await?;
        run(connection.as_ref(), &parent, DdlPlan::from_sql([statement.clone()]))
            .await
            .map_err(|error| unexpected(case, format!("{statement} failed: {error}")))?;
        let remade = named_index(case, &definition(connection.as_ref(), &parent).await?, &name)?;
        expect(case, remade == made, || {
            format!("{statement} made {remade:?}, and the index was {made:?}")
        })?;
    }
    drop_table(case, connection.as_ref(), ddl, &parent).await?;
    connection.close().await?;
    Ok(())
}

/// Case 6: a schema that drifted from what it was gets back to it by the
/// plan of a schema sync: a table is made again, another dropped, and a
/// third loses one column and gets one back with its index. A second
/// comparison then finds nothing to do.
pub async fn a_schema_sync_undoes_drift<E: ConformanceDdlEngine>(engine: E) -> Result<(), ConformanceFailure> {
    let case = SYNC_CASE;
    let connection = connect(case, &engine, writable()).await?;
    let connection = connection.as_ref();
    let dialect = connection.dialect();
    let ddl = ddl_of(case, dialect.as_ref())?;
    let step = Step { case, connection, ddl };
    let [parent, child, extra] =
        ["sync_parent", "sync_child", "sync_extra"].map(|name| engine.scratch_table(&unique(name)));
    let draft = parent_draft(case, &engine, dialect.as_ref(), ddl, &parent)?;
    create(case, &engine, connection, ddl, &draft).await?;
    create(case, &engine, connection, ddl, &child_draft(&engine, &child)).await?;
    let mut table = definition(connection, &parent).await?;
    step.index_label(&mut table, &parent).await?;
    step.reference_the_key(&mut table, &parent, &child).await?;
    let source = [
        definition(connection, &parent).await?,
        definition(connection, &child).await?,
    ];

    drop_table(case, connection, ddl, &child).await?;
    create(case, &engine, connection, ddl, &child_draft(&engine, &extra)).await?;
    let mut table = definition(connection, &parent).await?;
    let stray = DraftColumn::new("stray", DraftType::Typed(engine.text_type().to_owned()));
    let permission = table_permission(ddl.table_capabilities(&table).add_column);
    step.apply(&mut table, "add column", permission, |draft| draft.columns.push(stray))
        .await?;
    let permission = column_permission(ddl, &table, "label", |permissions| permissions.drop);
    step.apply(&mut table, "drop column", permission, |draft| {
        draft.indexes.retain(|index| index.primary);
        draft.columns.retain(|column| column.name != "label");
    })
    .await?;
    let target = [
        definition(connection, &parent).await?,
        definition(connection, &extra).await?,
    ];

    let compare = |target: &[TableDefinition]| {
        let side = |tables| SchemaSide {
            schema: parent.schema.as_deref(),
            tables,
            unreadable: &[],
            other_kinds: &[],
            complete: true,
        };
        diff_schemas(side(&source), side(target), &SchemaDiffOptions::default(), ddl)
    };
    let plan = plan_schema_sync(&compare(&target), ddl);
    // The sync leaves out a table the engine cannot make, and one it
    // cannot take a column from, as DuckDB's with an index.
    let creates = ddl.capabilities().create_table;
    let restores = target[0].column("stray").is_none()
        || column_permission(ddl, &target[0], "stray", |permissions| permissions.drop) == Permission::Allowed;
    let refused = usize::from(!creates) + usize::from(!restores);
    expect(case, plan.refused.len() == refused, || {
        format!("the sync refused {:?}", plan.refused)
    })?;
    for step in plan.steps {
        run(connection, &step.table, step.plan).await?;
    }

    let mut target = vec![definition(connection, &parent).await?];
    if creates {
        target.push(definition(connection, &child).await?);
    }
    let left: Vec<_> = compare(&target)
        .tables
        .into_iter()
        .filter(|table| table.has_changes())
        .collect();
    expect(case, left.len() == refused, || format!("the sync left {left:#?}"))?;
    if creates {
        drop_table(case, connection, ddl, &child).await?;
    }
    drop_table(case, connection, ddl, &parent).await?;
    connection.close().await?;
    Ok(())
}

/// Case 7: a truncate with no options empties a table and leaves it with
/// its columns. An engine that offers none has to refuse the plan.
pub async fn truncate_empties_the_table_and_keeps_it<E: ConformanceDdlEngine>(
    engine: E,
) -> Result<(), ConformanceFailure> {
    let case = TRUNCATE_CASE;
    let connection = connect(case, &engine, writable()).await?;
    let dialect = connection.dialect();
    let ddl = ddl_of(case, dialect.as_ref())?;
    let options = TruncateTableOptions::default();
    if !catalog_capabilities(dialect.as_ref()).truncate_table {
        let table = engine.scratch_table(&unique("ddl_truncate"));
        refused(
            case,
            "truncate",
            plan_truncate_table(dialect.as_ref(), &table, &options),
        )?;
        connection.close().await?;
        return Ok(());
    }
    let table = create_scratch_table(&engine, connection.as_ref(), "ddl_truncate").await?;
    let inserts = (1..)
        .zip(["first", "second", "third"])
        .map(|(id, label)| insert_sql(dialect.as_ref(), &table, id, label))
        .collect();
    apply(connection.as_ref(), &table, WriteKind::RowChanges, inserts).await?;
    let before = definition(connection.as_ref(), &table).await?;
    let rows = count(connection.as_ref(), &table).await?;
    expect(case, rows == 3, || format!("{rows} rows were written of 3"))?;

    let plan =
        plan_truncate_table(dialect.as_ref(), &table, &options).map_err(|error| planned(case, "truncate", error))?;
    run(connection.as_ref(), &table, plan).await?;

    let rows = count(connection.as_ref(), &table).await?;
    expect(case, rows == 0, || format!("{rows} rows are left after the truncate"))?;
    let after = definition(connection.as_ref(), &table).await?;
    let names = |table: &TableDefinition| -> Vec<String> {
        table.columns.iter().map(|column| column.name().to_owned()).collect()
    };
    expect(case, names(&before) == names(&after), || {
        format!("the columns were {:?} and are {:?}", names(&before), names(&after))
    })?;
    drop_table(case, connection.as_ref(), ddl, &table).await?;
    connection.close().await?;
    Ok(())
}

/// Case 8: a new schema is listed, and once dropped it is not. Where the
/// engine offers either step alone, the other has to be refused.
pub async fn created_schema_is_listed_until_dropped<E: ConformanceDdlEngine>(
    engine: E,
) -> Result<(), ConformanceFailure> {
    let case = SCHEMA_CASE;
    let connection = connect(case, &engine, writable()).await?;
    let dialect = connection.dialect();
    let capabilities = catalog_capabilities(dialect.as_ref());
    let name = unique("ddl_schema");
    let draft = SchemaDraft {
        name: name.clone(),
        ..SchemaDraft::default()
    };
    let create = plan_create_schema(dialect.as_ref(), &draft);
    let drop = plan_drop_schema(dialect.as_ref(), &name, DropSchemaOptions::default());
    if !capabilities.create_schema || !capabilities.drop_schema {
        if !capabilities.create_schema {
            refused(case, "create schema", create)?;
        }
        if !capabilities.drop_schema {
            refused(case, "drop schema", drop)?;
        }
        connection.close().await?;
        return Ok(());
    }
    let catalog = TableRef::new(Some(name.clone()), "");

    let create = create.map_err(|error| planned(case, "create schema", error))?;
    run(connection.as_ref(), &catalog, create).await?;
    let schemas = connection.list_schemas(within(CALL_DEADLINE)).await?;
    expect(case, lists(&schemas, &name), || {
        format!("{name} is not listed after the create: {schemas:?}")
    })?;

    let drop = drop.map_err(|error| planned(case, "drop schema", error))?;
    run(connection.as_ref(), &catalog, drop).await?;
    let schemas = connection.list_schemas(within(CALL_DEADLINE)).await?;
    expect(case, !lists(&schemas, &name), || {
        format!("{name} is still listed after the drop")
    })?;
    connection.close().await?;
    Ok(())
}

/// Case 9: a new database is listed, and once dropped it is not. A
/// keyspace gets a replication factor of one, with ScyllaDB's tablets
/// off, which SimpleStrategy needs. An engine whose new database needs a
/// first collection (MongoDB) is left to its own tests.
pub async fn created_database_is_listed_until_dropped<E: ConformanceDdlEngine>(
    engine: E,
) -> Result<(), ConformanceFailure> {
    let case = DATABASE_CASE;
    let connection = connect(case, &engine, writable()).await?;
    let dialect = connection.dialect();
    let capabilities = catalog_capabilities(dialect.as_ref());
    let fields = capabilities.database_fields;
    let name = unique("ddl_db");
    let mut draft = DatabaseDraft::named(name.clone());
    if fields.replication {
        draft.replication = Some(KeyspaceReplication::Simple { factor: 1 });
    }
    if fields.tablets {
        draft.tablets = Some(false);
    }
    let create = plan_create_database(dialect.as_ref(), &draft);
    let drop = plan_drop_database(dialect.as_ref(), &name, &DropDatabaseOptions::default());
    if !capabilities.create_database || !capabilities.drop_database || fields.first_collection {
        if !capabilities.create_database {
            refused(case, "create database", create)?;
        }
        if !capabilities.drop_database {
            refused(case, "drop database", drop)?;
        }
        connection.close().await?;
        return Ok(());
    }
    let catalog = TableRef::new(Some(name.clone()), "");

    let create = create.map_err(|error| planned(case, "create database", error))?;
    run(connection.as_ref(), &catalog, create).await?;
    let databases = connection.list_databases(within(CALL_DEADLINE)).await?;
    expect(case, lists(&databases, &name), || {
        format!("{name} is not listed after the create: {databases:?}")
    })?;

    let drop = drop.map_err(|error| planned(case, "drop database", error))?;
    run(connection.as_ref(), &catalog, drop).await?;
    let databases = connection.list_databases(within(CALL_DEADLINE)).await?;
    expect(case, !lists(&databases, &name), || {
        format!("{name} is still listed after the drop")
    })?;
    connection.close().await?;
    Ok(())
}

/// What the capabilities leave out has to be refused by its plan, never
/// sent.
fn refused(case: &'static str, step: &str, outcome: Result<DdlPlan, BuildDdlError>) -> Result<(), ConformanceFailure> {
    match outcome {
        Err(BuildDdlError::Unsupported(_)) => Ok(()),
        outcome => Err(unexpected(
            case,
            format!("{step} is not offered and the plan answered {outcome:?}"),
        )),
    }
}

fn lists(schemas: &[SchemaInfo], name: &str) -> bool {
    schemas.iter().any(|schema| schema.name == name)
}

fn named_index(case: &'static str, table: &TableDefinition, name: &str) -> Result<IndexInfo, ConformanceFailure> {
    table
        .indexes
        .iter()
        .find(|index| index.name == name)
        .cloned()
        .ok_or_else(|| unexpected(case, format!("no index {name} in {:?}", table.indexes)))
}

fn ddl_of<'a>(case: &'static str, dialect: &'a dyn SqlDialect) -> Result<&'a dyn DdlDialect, ConformanceFailure> {
    dialect
        .ddl()
        .ok_or_else(|| unexpected(case, "the connection's dialect has no DDL dialect"))
}

fn planned(case: &'static str, step: &str, error: BuildDdlError) -> ConformanceFailure {
    unexpected(case, format!("{step} did not plan: {error}"))
}

/// `id` keyed, `label` with a literal default that needs quoting, and
/// `created_at` with the engine's own current-timestamp expression. An
/// engine with no column defaults or no NOT NULL (CQL) gets neither.
fn parent_draft<E: ConformanceDdlEngine>(
    case: &'static str,
    engine: &E,
    dialect: &dyn SqlDialect,
    ddl: &dyn DdlDialect,
    table: &TableRef,
) -> Result<TableDraft, ConformanceFailure> {
    let capabilities = ddl.capabilities();
    let mut id = DraftColumn::new("id", DraftType::Typed(engine.integer_type().to_owned()));
    id.primary_key = true;
    id.nullable = false;
    let mut label = DraftColumn::new("label", DraftType::Typed(engine.text_type().to_owned()));
    label.nullable = !capabilities.required_columns;
    let mut created = DraftColumn::new("created_at", DraftType::Typed(engine.timestamp_type().to_owned()));
    if capabilities.column_defaults {
        label.default = ColumnDefault::Literal(Value::Text("it's".to_owned()));
        let now = dialect
            .parse_expression(engine.current_timestamp_expression())
            .map_err(|error| unexpected(case, format!("the current-timestamp expression did not parse: {error}")))?;
        created.default = ColumnDefault::Expression(now);
    }
    let mut draft = TableDraft::new(table.clone());
    draft.columns = vec![id, label, created];
    Ok(draft)
}

fn child_draft<E: ConformanceDdlEngine>(engine: &E, table: &TableRef) -> TableDraft {
    let mut id = DraftColumn::new("id", DraftType::Typed(engine.integer_type().to_owned()));
    id.primary_key = true;
    id.nullable = false;
    let parent_id = DraftColumn::new("parent_id", DraftType::Typed(engine.integer_type().to_owned()));
    let mut draft = TableDraft::new(table.clone());
    draft.columns = vec![id, parent_id];
    draft
}

/// Through the plan, or through the engine's own SQL where the dialect
/// creates no tables, which the plan has to say rather than send.
async fn create<E: ConformanceDdlEngine>(
    case: &'static str,
    engine: &E,
    connection: &dyn Connection,
    ddl: &dyn DdlDialect,
    draft: &TableDraft,
) -> Result<(), ConformanceFailure> {
    let plan = match (ddl.capabilities().create_table, ddl.plan_create_table(draft)) {
        (true, Ok(plan)) => plan,
        (false, Err(BuildDdlError::Unsupported(DdlOperation::CreateTable))) => {
            let sql = engine
                .create_table_sql(ddl.sql_dialect(), &draft.table, &draft.columns)
                .ok_or_else(|| unexpected(case, "the engine creates no tables and gave no CREATE TABLE of its own"))?;
            DdlPlan::from_sql([sql])
        }
        (allowed, outcome) => {
            return Err(unexpected(
                case,
                format!("create_table is {allowed} and the plan answered {outcome:?}"),
            ));
        }
    };
    run(connection, &draft.table, plan).await?;
    Ok(())
}

async fn run(connection: &dyn Connection, table: &TableRef, plan: DdlPlan) -> Result<WriteReport, DriverError> {
    connection
        .write_batch(&plan.into_write_batch(table.clone()), within(CALL_DEADLINE))
        .await
}

async fn definition(connection: &dyn Connection, table: &TableRef) -> Result<TableDefinition, ConformanceFailure> {
    Ok(connection.fetch_table_definition(table, within(CALL_DEADLINE)).await?)
}

async fn drop_table(
    case: &'static str,
    connection: &dyn Connection,
    ddl: &dyn DdlDialect,
    table: &TableRef,
) -> Result<(), ConformanceFailure> {
    let plan = ddl
        .plan_drop_table(table, DropTableOptions::default())
        .map_err(|error| planned(case, "drop table", error))?;
    run(connection, table, plan).await?;
    Ok(())
}

fn table_permission(allowed: bool) -> Permission {
    Permission::unless(allowed, RefusalReason::EngineUnsupported)
}

fn column_permission(
    ddl: &dyn DdlDialect,
    table: &TableDefinition,
    column: &str,
    pick: impl FnOnce(tablepro_core::ddl::ColumnCapabilities) -> Permission,
) -> Permission {
    match table.column(column) {
        Some(definition) => pick(ddl.column_capabilities(table, definition)),
        None => Permission::Refused(RefusalReason::UnreadableDefinition),
    }
}

fn rename(draft: &mut TableDraft, from: &str, to: &str) {
    edit_column(draft, from, |column| column.name = to.to_owned());
}

fn edit_column(draft: &mut TableDraft, name: &str, edit: impl FnOnce(&mut DraftColumn)) {
    if let Some(column) = draft.columns.iter_mut().find(|column| column.name == name) {
        edit(column);
    }
}

/// One edit of an existing table, planned against its definition as
/// last read.
struct Step<'a> {
    case: &'static str,
    connection: &'a dyn Connection,
    ddl: &'a dyn DdlDialect,
}

impl Step<'_> {
    /// Whether the change was made. An allowed change must plan, apply
    /// and read back as drafted; a refused one must be refused by the
    /// plan too.
    async fn apply(
        &self,
        table: &mut TableDefinition,
        step: &str,
        permission: Permission,
        edit: impl FnOnce(&mut TableDraft),
    ) -> Result<bool, ConformanceFailure> {
        let mut draft = TableDraft::from_definition(table);
        edit(&mut draft);
        let planned = self.ddl.plan_alter_table(table, &diff_table(table, &draft));
        match (&permission, planned) {
            (Permission::Allowed, Ok(plan)) => {
                run(self.connection, &table.table, plan).await?;
                *table = definition(self.connection, &draft.table).await?;
                matches_draft(self.case, step, self.ddl, table, &draft)?;
                Ok(true)
            }
            (Permission::Refused(_), Err(BuildDdlError::Unsupported(_) | BuildDdlError::Refused { .. })) => Ok(false),
            (_, outcome) => Err(unexpected(
                self.case,
                format!("{step}: the capabilities say {permission:?} and the plan answered {outcome:?}"),
            )),
        }
    }

    /// Add a column, then rename it, make it NOT NULL and give it a
    /// default, as far as the engine allows. The column's name after.
    async fn change_columns(
        &self,
        table: &mut TableDefinition,
        text_type: &str,
    ) -> Result<&'static str, ConformanceFailure> {
        let ddl = self.ddl;
        let note = DraftColumn::new("note", DraftType::Typed(text_type.to_owned()));
        let permission = table_permission(ddl.table_capabilities(table).add_column);
        self.apply(table, "add column", permission, |draft| draft.columns.push(note))
            .await?;

        let permission = column_permission(ddl, table, "note", |permissions| permissions.rename);
        self.apply(table, "rename column", permission, |draft| {
            rename(draft, "note", "remark")
        })
        .await?;
        let remark = if table.column("remark").is_some() {
            "remark"
        } else {
            "note"
        };

        let permission = column_permission(ddl, table, remark, |permissions| permissions.alter_nullability);
        self.apply(table, "change nullability", permission, |draft| {
            edit_column(draft, remark, |column| column.nullable = false)
        })
        .await?;

        let permission = column_permission(ddl, table, remark, |permissions| permissions.alter_default);
        self.apply(table, "change default", permission, |draft| {
            edit_column(draft, remark, |column| {
                column.default = ColumnDefault::Literal(Value::Text("none".to_owned()));
            })
        })
        .await?;
        Ok(remark)
    }

    async fn index_label(&self, table: &mut TableDefinition, parent: &TableRef) -> Result<(), ConformanceFailure> {
        let index = IndexInfo {
            schema: None,
            name: format!("{}_label", parent.name),
            keys: vec![IndexKey::Column {
                name: "label".to_owned(),
                descending: false,
            }],
            unique: false,
            primary: false,
            predicate: None,
            definition: None,
            constraint: None,
        };
        let permission = table_permission(self.ddl.table_capabilities(table).create_index);
        self.apply(table, "create index", permission, |draft| draft.indexes.push(index))
            .await?;
        Ok(())
    }

    /// Point a foreign key of `child` at `parent`'s key, whose
    /// permissions then name the foreign key that holds it. `table` is
    /// `parent` read again.
    async fn reference_the_key(
        &self,
        table: &mut TableDefinition,
        parent: &TableRef,
        child: &TableRef,
    ) -> Result<(), ConformanceFailure> {
        let mut child_table = definition(self.connection, child).await?;
        let key = ForeignKeyInfo {
            name: format!("{}_fk", child.name),
            columns: vec!["parent_id".to_owned()],
            ref_schema: parent.schema.clone(),
            ref_table: parent.name.clone(),
            ref_columns: vec!["id".to_owned()],
            on_delete: None,
            on_update: None,
            details: tablepro_core::ddl::ForeignKeyDetails::default(),
        };
        let key_name = key.name.clone();
        let permission = table_permission(self.ddl.table_capabilities(&child_table).add_foreign_key);
        let added = self
            .apply(&mut child_table, "add foreign key", permission, |draft| {
                draft.foreign_keys.push(key)
            })
            .await?;
        if !added {
            return Ok(());
        }
        *table = definition(self.connection, parent).await?;
        let permission = column_permission(self.ddl, table, "label", |permissions| permissions.alter_primary_key);
        let names_the_key = matches!(
            &permission,
            Permission::Refused(RefusalReason::ReferencedByForeignKeys(keys)) if keys.contains(&key_name)
        );
        expect(self.case, names_the_key, || {
            format!("the referenced primary key reads as {permission:?}, not held by {key_name}")
        })
    }

    /// The table under its new name, or `parent` where the engine can't
    /// rename a table.
    async fn rename_table(
        &self,
        table: &mut TableDefinition,
        parent: TableRef,
    ) -> Result<TableRef, ConformanceFailure> {
        let renamed = TableRef::new(parent.schema.clone(), unique("ddl_renamed"));
        let new_name = renamed.name.clone();
        let permission = table_permission(self.ddl.table_capabilities(table).rename_table);
        let moved = self
            .apply(table, "rename table", permission, |draft| draft.table.name = new_name)
            .await?;
        if !moved {
            return Ok(parent);
        }
        // A name the server resolved against the session's default schema
        // would have moved the table out of its own.
        let scope = renamed
            .schema
            .clone()
            .map_or(ObjectScope::DefaultSchema, ObjectScope::Schema);
        let objects = self.connection.list_objects(&scope, within(CALL_DEADLINE)).await?;
        let listed = objects
            .iter()
            .any(|object| object.kind == ObjectKind::Table && object.name == renamed.name);
        expect(self.case, listed, || {
            format!("{} is not listed in {scope:?} after the rename", renamed.name)
        })?;
        Ok(renamed)
    }

    async fn drop_tables(&self, child: &TableRef, parent: &TableRef) -> Result<(), ConformanceFailure> {
        let drop = DropTableOptions {
            if_exists: false,
            cascade: self.ddl.capabilities().drop_table_cascade,
        };
        for dropped in [child, parent] {
            let plan = self
                .ddl
                .plan_drop_table(dropped, drop)
                .map_err(|error| planned(self.case, "drop table", error))?;
            run(self.connection, dropped, plan).await?;
        }
        let objects = self
            .connection
            .list_objects(&ObjectScope::DefaultSchema, within(CALL_DEADLINE))
            .await?;
        let left: Vec<&str> = objects
            .iter()
            .filter(|object| object.kind == ObjectKind::Table)
            .filter(|object| object.name == parent.name || object.name == child.name)
            .map(|object| object.name.as_str())
            .collect();
        expect(self.case, left.is_empty(), || {
            format!("{left:?} are still listed after the drop")
        })
    }
}

/// Names and order, nullability and defaults of the columns, the keys of
/// every index the draft holds and every foreign key it declares. The
/// server may add an index of its own, as MySQL does for a foreign key.
/// An engine that orders a table's columns itself (CQL) is held to the
/// same columns in any order.
fn matches_draft(
    case: &'static str,
    step: &str,
    ddl: &dyn DdlDialect,
    table: &TableDefinition,
    draft: &TableDraft,
) -> Result<(), ConformanceFailure> {
    let mut names: Vec<&str> = table.columns.iter().map(ColumnDefinition::name).collect();
    let mut drafted: Vec<&str> = draft.columns.iter().map(|column| column.name.as_str()).collect();
    if !ddl.capabilities().declared_column_order {
        names.sort_unstable();
        drafted.sort_unstable();
    }
    expect(case, names == drafted, || {
        format!("after {step} the columns are {names:?}, not {drafted:?}")
    })?;
    for drafted in &draft.columns {
        let Some(column) = table.column(&drafted.name) else {
            continue;
        };
        expect(case, column.info.nullable == drafted.nullable, || {
            format!("after {step} {} has nullable {}", drafted.name, column.info.nullable)
        })?;
        expect(case, same_default(&column.info.default, &drafted.default), || {
            format!(
                "after {step} {} reads its default as {:?}, not {:?}",
                drafted.name, column.info.default, drafted.default
            )
        })?;
    }
    for index in draft.indexes.iter().filter(|index| !index.primary) {
        let read = table.indexes.iter().find(|read| read.name == index.name);
        expect(case, read.is_some_and(|read| read.keys == index.keys), || {
            format!("after {step} index {} reads as {read:?}", index.name)
        })?;
    }
    for key in &draft.foreign_keys {
        let read = table.foreign_keys.iter().any(|read| {
            read.columns == key.columns && read.ref_table == key.ref_table && read.ref_columns == key.ref_columns
        });
        expect(case, read, || {
            format!(
                "after {step} foreign key {} is not in {:?}",
                key.name, table.foreign_keys
            )
        })?;
    }
    Ok(())
}

/// A server keeps an expression in its own spelling: SQL Server wraps
/// it in parentheses and MariaDB adds them to a bare function, so the
/// comparison leaves out case, spaces and parentheses.
fn same_default(read: &ColumnDefault, drafted: &ColumnDefault) -> bool {
    let normal = |text: &str| -> String {
        text.chars()
            .filter(|character| !character.is_whitespace() && !matches!(character, '(' | ')'))
            .flat_map(char::to_lowercase)
            .collect()
    };
    match (read, drafted) {
        (ColumnDefault::None, ColumnDefault::None) => true,
        (ColumnDefault::Literal(read), ColumnDefault::Literal(drafted)) => read == drafted,
        (ColumnDefault::Expression(read), ColumnDefault::Expression(drafted)) => {
            normal(read.as_sql()) == normal(drafted.as_sql())
        }
        _ => false,
    }
}

/// What a recreated column has to keep. The SQL Server default
/// constraint's name is left out: the server names it afresh.
#[derive(Debug, PartialEq)]
struct ColumnShape {
    name: String,
    declaration: Option<String>,
    nullable: bool,
    primary_key: bool,
    auto_increment: bool,
    generated: bool,
    default: ColumnDefault,
    comment: Option<String>,
}

impl ColumnShape {
    fn of(column: &ColumnDefinition) -> Self {
        let info = &column.info;
        Self {
            name: info.name.clone(),
            declaration: info
                .column_type
                .catalog
                .as_ref()
                .map(|catalog| catalog.declaration.as_sql().to_owned()),
            nullable: info.nullable,
            primary_key: info.primary_key,
            auto_increment: info.is_auto_increment,
            generated: info.is_generated,
            default: info.default.clone(),
            comment: info.comment.clone(),
        }
    }
}

fn secondary_indexes(table: &TableDefinition) -> Vec<(String, Vec<IndexKey>)> {
    let mut indexes: Vec<(String, Vec<IndexKey>)> = table
        .indexes
        .iter()
        .filter(|index| !index.primary)
        .map(|index| (index.name.clone(), index.keys.clone()))
        .collect();
    indexes.sort_by(|a, b| a.0.cmp(&b.0));
    indexes
}

#[cfg(test)]
mod tests {
    use tablepro_core::column::SqlExpression;

    use super::*;
    use crate::ConnectionScript;
    use crate::conformance::ConformanceDdlEngine;
    use crate::conformance::fake_engine::{FakeEngine, FakeScenario};

    struct NoDdl;

    impl FakeScenario for NoDdl {
        fn script() -> ConnectionScript {
            FakeEngine::<Self>::base_script()
        }
    }

    impl ConformanceDdlEngine for FakeEngine<NoDdl> {
        fn integer_type(&self) -> &'static str {
            "integer"
        }

        fn text_type(&self) -> &'static str {
            "text"
        }

        fn timestamp_type(&self) -> &'static str {
            "timestamp"
        }

        fn current_timestamp_expression(&self) -> &'static str {
            "CURRENT_TIMESTAMP"
        }
    }

    #[tokio::test]
    async fn a_connection_without_a_ddl_dialect_fails_the_case() {
        let outcome = ddl_plans_apply_and_read_back(FakeEngine::<NoDdl>::new()).await;

        assert!(
            matches!(&outcome, Err(ConformanceFailure::Expectation { case: APPLY_CASE, detail }) if detail.contains("no DDL dialect")),
            "{outcome:?}"
        );
    }

    #[test]
    fn a_server_spelled_expression_is_the_same_default() {
        let expression = |text: &str| ColumnDefault::Expression(SqlExpression::from_catalog_text(text));

        assert!(same_default(&expression("(getdate())"), &expression("getdate()")));
        assert!(same_default(
            &expression("current_timestamp()"),
            &expression("CURRENT_TIMESTAMP")
        ));
        assert!(!same_default(&expression("now()"), &expression("today()")));
        assert!(!same_default(
            &ColumnDefault::Literal(Value::Text("it's".to_owned())),
            &expression("'it''s'")
        ));
    }
}
