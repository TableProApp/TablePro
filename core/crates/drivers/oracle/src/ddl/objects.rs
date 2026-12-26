use tablepro_core::ddl::{
    BuildDdlError, ColumnReorder, ColumnVisibility, DdlOperation, DdlPlan, DdlPrecondition, IdentityStyle,
    TableDefinition, columns_to_append,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{ObjectKind, TableRef};
use tablepro_core::statement::StatementBuilder;

use super::drop::drop_statement;
use crate::dialect::{OracleDialect, quote, string_literal};

const NO_SUCH_OBJECT: i32 = -4_043;
const NO_SUCH_TRIGGER: i32 = -4_080;

pub(super) fn drop_program(
    dialect: &OracleDialect,
    kind: ObjectKind,
    name: &TableRef,
    if_exists: bool,
) -> Result<DdlPlan, BuildDdlError> {
    let (keyword, missing) = match kind {
        ObjectKind::Function => ("FUNCTION", NO_SUCH_OBJECT),
        ObjectKind::Procedure => ("PROCEDURE", NO_SUCH_OBJECT),
        ObjectKind::Trigger => ("TRIGGER", NO_SUCH_TRIGGER),
        _ => return Err(BuildDdlError::Unsupported(DdlOperation::DropProgram)),
    };
    let drop = drop_statement(dialect, keyword, &dialect.qualify(name), if_exists.then_some(missing));
    Ok(DdlPlan::from_sql([drop]))
}

pub(super) fn rename_object(
    dialect: &OracleDialect,
    kind: ObjectKind,
    name: &TableRef,
    to: &str,
) -> Result<DdlPlan, BuildDdlError> {
    match kind {
        ObjectKind::View => Ok(rename_view(name, to)),
        ObjectKind::MaterializedView => Ok(DdlPlan::from_sql([format!(
            "ALTER MATERIALIZED VIEW {} RENAME TO {}",
            dialect.qualify(name),
            quote(to)
        )])),
        _ => Err(BuildDdlError::Unsupported(DdlOperation::RenameObject)),
    }
}

// ALTER VIEW has no RENAME. This one takes no schema, works only in the login's own, and renames a table or a sequence
// of that name as readily.
fn rename_view(name: &TableRef, to: &str) -> DdlPlan {
    let own = name
        .schema
        .as_deref()
        .filter(|schema| !schema.is_empty())
        .map(|schema| format!(" AND USER = {}", string_literal(schema)))
        .unwrap_or_default();
    let mut probe = StatementBuilder::new();
    probe.push_sql(&format!(
        "SELECT COUNT(*) FROM sys.user_views WHERE view_name = {}{own}",
        string_literal(&name.name)
    ));
    let mut plan = DdlPlan::from_sql([format!("RENAME {} TO {}", quote(&name.name), quote(to))]);
    plan.precondition = Some(DdlPrecondition {
        probe: probe.finish(),
        rows: 1,
    });
    plan
}

pub(super) fn comment_on(
    dialect: &OracleDialect,
    kind: ObjectKind,
    name: &TableRef,
    comment: &str,
) -> Result<DdlPlan, BuildDdlError> {
    let keyword = match kind {
        ObjectKind::Table | ObjectKind::PartitionedTable | ObjectKind::View => "TABLE",
        ObjectKind::MaterializedView => "MATERIALIZED VIEW",
        _ => return Err(BuildDdlError::Unsupported(DdlOperation::SetObjectComment)),
    };
    Ok(DdlPlan::from_sql([format!(
        "COMMENT ON {keyword} {} IS {}",
        dialect.qualify(name),
        string_literal(comment)
    )]))
}

// A column made invisible and visible again goes to the end, and the table reads no row to do it. One at a time, since
// Oracle commits each statement and the column is hidden between the two.
pub(super) fn reorder_columns(
    dialect: &OracleDialect,
    table: &TableDefinition,
    wanted: &[String],
) -> Result<ColumnReorder, BuildDdlError> {
    if dialect.major_version() < 12 {
        return Err(BuildDdlError::Unsupported(DdlOperation::ReorderColumns));
    }
    // An invisible column has no place, and would get one.
    let current: Vec<&str> = table
        .columns
        .iter()
        .filter(|column| column.attributes.visibility == ColumnVisibility::Visible)
        .map(|column| column.name())
        .collect();
    let moved = columns_to_append(&current, wanted).ok_or(BuildDdlError::NotAsReviewed)?;
    let modify = |name: &String, visibility: &str| {
        format!(
            "ALTER TABLE {} MODIFY ({} {visibility})",
            dialect.qualify(&table.table),
            quote(name)
        )
    };
    Ok(ColumnReorder {
        plan: DdlPlan::from_sql(
            moved
                .iter()
                .flat_map(|name| [modify(name, "INVISIBLE"), modify(name, "VISIBLE")]),
        ),
        compensation: DdlPlan::from_sql(moved.iter().map(|name| modify(name, "VISIBLE"))),
    })
}

// MODIFY restates how the column is generated. An ALWAYS gets it back, which a copy made BY DEFAULT to write its
// numbers. Any other keeps what the table has, ON NULL included.
pub(super) fn restart_identity(dialect: &OracleDialect, table: &TableDefinition) -> DdlPlan {
    const RESTART: &str = " AS IDENTITY (START WITH LIMIT VALUE))";
    let target = dialect.qualify(&table.table);
    let numbered = table
        .columns
        .iter()
        .filter(|column| column.attributes.identity != IdentityStyle::None);
    DdlPlan::from_sql(numbered.map(|column| {
        let modify = format!("ALTER TABLE {target} MODIFY ({} GENERATED ", quote(column.name()));
        if column.attributes.identity == IdentityStyle::GeneratedAlways {
            return format!("{modify}ALWAYS{RESTART}");
        }
        let owner = table
            .table
            .schema
            .as_deref()
            .filter(|schema| !schema.is_empty())
            .map_or_else(|| "SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')".to_owned(), string_literal);
        // A package named SYS in the current schema would take `sys.` here.
        [
            "DECLARE".to_owned(),
            "  generation VARCHAR2(10);".to_owned(),
            "  on_null VARCHAR2(3);".to_owned(),
            "BEGIN".to_owned(),
            "  SELECT i.generation_type, c.default_on_null INTO generation, on_null".to_owned(),
            "    FROM all_tab_identity_cols i JOIN all_tab_columns c".to_owned(),
            "      ON c.owner = i.owner AND c.table_name = i.table_name AND c.column_name = i.column_name".to_owned(),
            format!(
                "    WHERE i.owner = {owner} AND i.table_name = {} AND i.column_name = {};",
                string_literal(&table.table.name),
                string_literal(column.name())
            ),
            format!("  EXECUTE IMMEDIATE {}", string_literal(&modify)),
            "    || CASE WHEN generation = 'ALWAYS' THEN 'ALWAYS' WHEN on_null = 'YES' THEN 'BY DEFAULT ON NULL'"
                .to_owned(),
            format!("      ELSE 'BY DEFAULT' END || {};", string_literal(RESTART)),
            "EXCEPTION".to_owned(),
            "  WHEN NO_DATA_FOUND THEN NULL;".to_owned(),
            "END;".to_owned(),
        ]
        .join("\n")
    }))
}

#[cfg(test)]
mod tests {
    use tablepro_core::ddl::DdlDialect;

    use super::super::tests::{numbered, orders, sql, table};
    use super::*;

    const V23: OracleDialect = OracleDialect::new(23);
    const V11: OracleDialect = OracleDialect::new(11);

    #[test]
    fn a_program_is_dropped_by_its_name() {
        let drop = |dialect: OracleDialect, kind, if_exists| {
            sql(dialect.plan_drop_program(kind, &table("TWICE"), if_exists)).concat()
        };

        assert_eq!(
            drop(V23, ObjectKind::Function, false),
            "DROP FUNCTION \"SHOP\".\"TWICE\""
        );
        assert_eq!(
            drop(V23, ObjectKind::Procedure, true),
            "DROP PROCEDURE IF EXISTS \"SHOP\".\"TWICE\""
        );
        let old = drop(V11, ObjectKind::Trigger, true);
        assert!(
            old.contains("'DROP TRIGGER \"SHOP\".\"TWICE\"'") && old.contains("!= -4080"),
            "{old}"
        );
        assert!(drop(V11, ObjectKind::Function, true).contains("!= -4043"));
        assert_eq!(
            V23.plan_drop_program(ObjectKind::Table, &table("T"), false),
            Err(BuildDdlError::Unsupported(DdlOperation::DropProgram))
        );
    }

    #[test]
    fn a_view_is_renamed_only_while_it_is_the_logins_own() {
        let plan = V23.plan_rename_object(ObjectKind::View, &table("it's"), "New").unwrap();
        let guard = plan.precondition.as_ref().unwrap();

        assert_eq!(plan.sql(), ["RENAME \"it's\" TO \"New\""]);
        assert_eq!(guard.rows, 1);
        assert_eq!(
            guard.probe.sql(),
            "SELECT COUNT(*) FROM sys.user_views WHERE view_name = 'it''s' AND USER = 'SHOP'"
        );
        assert_eq!(
            sql(V23.plan_rename_object(ObjectKind::MaterializedView, &table("M"), "N")),
            ["ALTER MATERIALIZED VIEW \"SHOP\".\"M\" RENAME TO \"N\""]
        );
    }

    #[test]
    fn a_comment_is_written_on_what_the_server_calls_the_object() {
        let comment = |kind, text| sql(V23.plan_comment_on(kind, &table("T"), text)).concat();

        assert_eq!(
            comment(ObjectKind::View, "it's"),
            "COMMENT ON TABLE \"SHOP\".\"T\" IS 'it''s'"
        );
        assert_eq!(
            comment(ObjectKind::PartitionedTable, ""),
            "COMMENT ON TABLE \"SHOP\".\"T\" IS ''"
        );
        assert_eq!(
            comment(ObjectKind::MaterializedView, "m"),
            "COMMENT ON MATERIALIZED VIEW \"SHOP\".\"T\" IS 'm'"
        );
        assert!(V23.plan_comment_on(ObjectKind::Sequence, &table("T"), "s").is_err());
    }

    #[test]
    fn columns_move_by_hiding_and_showing_them() {
        let wanted = ["ID", "NOTE", "STATUS"].map(str::to_owned);
        let mut table = orders();
        let mut hidden = table.columns[2].clone();
        hidden.info.name = "HIDDEN".to_owned();
        hidden.attributes.visibility = ColumnVisibility::Invisible;
        table.columns.insert(0, hidden);

        let moved = V23.plan_reorder_columns(&table, &wanted).unwrap();

        assert_eq!(
            moved.plan.sql(),
            [
                "ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"STATUS\" INVISIBLE)",
                "ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"STATUS\" VISIBLE)",
            ]
        );
        assert_eq!(moved.compensation.sql(), [moved.plan.sql()[1]]);
        assert_eq!(
            V23.plan_reorder_columns(&table, &wanted[..2]),
            Err(BuildDdlError::NotAsReviewed)
        );
        assert_eq!(
            V11.plan_reorder_columns(&table, &wanted),
            Err(BuildDdlError::Unsupported(DdlOperation::ReorderColumns))
        );
    }

    #[test]
    fn numbering_goes_on_after_the_highest_number() {
        let restart = |identity| {
            let mut table = orders();
            table.columns = vec![numbered("ID", identity)];
            sql(V23.plan_restart_identity(&table)).concat()
        };

        assert_eq!(
            restart(IdentityStyle::GeneratedAlways),
            "ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"ID\" GENERATED ALWAYS AS IDENTITY (START WITH LIMIT VALUE))"
        );
        let kept = restart(IdentityStyle::GeneratedByDefault);
        assert!(
            kept.contains("i.owner = 'SHOP' AND i.table_name = 'ORDERS' AND i.column_name = 'ID';"),
            "{kept}"
        );
        assert!(
            kept.contains("'ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"ID\" GENERATED '"),
            "{kept}"
        );
        assert_eq!(restart(IdentityStyle::None), "");
    }
}
