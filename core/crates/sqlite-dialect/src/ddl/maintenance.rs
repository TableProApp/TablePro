//! SQLite maintenance statements, in the forms SQLite 3.54 reads.
//! VACUUM and the integrity check act on the whole file and never in
//! the statement, so no object is spelled even when one was clicked;
//! ANALYZE and REINDEX on a view succeed and do nothing, so views are
//! not offered them, and neither has a form for one schema, which a
//! spelled name alone would read as a collation or a table.

use tablepro_core::ddl::{
    BuildDdlError, DdlOperation, DdlPlan, MaintenanceInfo, MaintenanceKind, MaintenanceOptions, MaintenanceScope,
    MaintenanceTarget, checked_options, target_table,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::TableRef;

use crate::catalog::MAIN_SCHEMA;
use crate::dialect::{SqliteDialect, SqliteHost};

const TABLE_KINDS: &[MaintenanceKind] = &[MaintenanceKind::Table];

pub(crate) fn operations(host: SqliteHost) -> Vec<MaintenanceInfo> {
    let mut operations = vec![
        MaintenanceInfo {
            operation: DdlOperation::Vacuum,
            scope: MaintenanceScope::Database,
            applies_to: &[],
            options: Vec::new(),
        },
        MaintenanceInfo {
            operation: DdlOperation::Analyze,
            scope: MaintenanceScope::ObjectOrDatabase,
            applies_to: TABLE_KINDS,
            options: Vec::new(),
        },
        MaintenanceInfo {
            operation: DdlOperation::Reindex,
            scope: MaintenanceScope::ObjectOrDatabase,
            applies_to: TABLE_KINDS,
            options: Vec::new(),
        },
        MaintenanceInfo {
            operation: DdlOperation::IntegrityCheck,
            scope: MaintenanceScope::Database,
            applies_to: &[],
            options: Vec::new(),
        },
    ];
    if host == SqliteHost::LibSqlServer {
        operations.retain(|offered| !matches!(offered.operation, DdlOperation::Vacuum | DdlOperation::Analyze));
    }
    operations
}

pub(crate) fn plan(
    dialect: &SqliteDialect,
    operation: DdlOperation,
    options: &MaintenanceOptions,
    target: &MaintenanceTarget,
) -> Result<DdlPlan, BuildDdlError> {
    let info = operations(dialect.host())
        .into_iter()
        .find(|offered| offered.operation == operation)
        .ok_or(BuildDdlError::Unsupported(operation))?;
    checked_options(operation, &info, options)?;
    // A bare name is read as a collation or a schema before a table, so a table in the opened file is spelled `main`.
    let table = target_table(target).map(|table| match table.schema {
        Some(_) => table,
        None => TableRef::new(Some(MAIN_SCHEMA.to_owned()), table.name),
    });
    // A schema the file does not carry names an attached database; the
    // opened file itself is `main`, which VACUUM spells bare.
    let attached = match target.schema.as_deref() {
        None | Some("") => None,
        Some(schema) => Some(schema),
    };
    let sql = match operation {
        DdlOperation::Vacuum => match attached {
            Some(schema) if !schema.eq_ignore_ascii_case(MAIN_SCHEMA) => {
                format!("VACUUM {}", dialect.quote_identifier(schema))
            }
            _ => "VACUUM".to_owned(),
        },
        DdlOperation::Analyze => match table.as_ref() {
            Some(table) => format!("ANALYZE {}", dialect.qualify(table)),
            None => match attached {
                // A schema alone is a whole-schema form, and `main`
                // spells the opened file.
                Some(schema) => format!("ANALYZE {}", dialect.quote_identifier(schema)),
                None => "ANALYZE".to_owned(),
            },
        },
        DdlOperation::Reindex => match table.as_ref() {
            Some(table) => format!("REINDEX {}", dialect.qualify(table)),
            None => match attached {
                None => "REINDEX".to_owned(),
                Some(_) => return Err(BuildDdlError::Unsupported(DdlOperation::Reindex)),
            },
        },
        DdlOperation::IntegrityCheck => match attached {
            Some(schema) => format!("PRAGMA {}.integrity_check", dialect.quote_identifier(schema)),
            None => "PRAGMA integrity_check".to_owned(),
        },
        _ => return Err(BuildDdlError::Unsupported(operation)),
    };
    Ok(DdlPlan::from_sql([sql]))
}

#[cfg(test)]
mod tests {

    use tablepro_core::WriteKind;
    use tablepro_core::ddl::{MaintenanceOptions, MaintenanceTarget, plan_maintenance};

    use crate::catalog::SqliteVersion;
    use crate::dialect::SqliteDialect;

    use super::*;

    fn dialect() -> SqliteDialect {
        SqliteDialect::new(SqliteVersion::new(3, 46, 0))
    }

    fn sql(
        dialect: &SqliteDialect,
        operation: DdlOperation,
        options: &MaintenanceOptions,
        target: &MaintenanceTarget,
    ) -> Vec<String> {
        plan_maintenance(dialect, operation, options, target)
            .expect("the operation plans")
            .sql()
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    fn options(pairs: &[(&str, &str)]) -> MaintenanceOptions {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    fn table(schema: Option<&str>) -> MaintenanceTarget {
        MaintenanceTarget {
            database: None,
            schema: schema.map(str::to_owned),
            table: Some("orders".to_owned()),
        }
    }

    #[test]
    fn vacuum_never_names_an_object() {
        let d = dialect();
        assert_eq!(
            sql(&d, DdlOperation::Vacuum, &MaintenanceOptions::new(), &table(None)),
            ["VACUUM"]
        );
        assert_eq!(
            sql(
                &d,
                DdlOperation::Vacuum,
                &MaintenanceOptions::new(),
                &table(Some("main"))
            ),
            ["VACUUM"]
        );
    }

    #[test]
    fn analyze_names_the_table_and_the_whole_file() {
        let d = dialect();
        assert_eq!(
            sql(
                &d,
                DdlOperation::Analyze,
                &MaintenanceOptions::new(),
                &table(Some("main"))
            ),
            ["ANALYZE \"main\".\"orders\""]
        );
        assert_eq!(
            sql(&d, DdlOperation::Analyze, &MaintenanceOptions::new(), &table(None)),
            ["ANALYZE \"main\".\"orders\""]
        );
        let whole = MaintenanceTarget::default();
        assert_eq!(
            sql(&d, DdlOperation::Analyze, &MaintenanceOptions::new(), &whole),
            ["ANALYZE"]
        );
    }

    #[test]
    fn reindex_on_a_schema_alone_is_refused() {
        let d = dialect();
        assert_eq!(
            sql(
                &d,
                DdlOperation::Reindex,
                &MaintenanceOptions::new(),
                &table(Some("main"))
            ),
            ["REINDEX \"main\".\"orders\""]
        );
        assert_eq!(
            sql(&d, DdlOperation::Reindex, &MaintenanceOptions::new(), &table(None)),
            ["REINDEX \"main\".\"orders\""]
        );
        let whole = MaintenanceTarget::default();
        assert_eq!(
            sql(&d, DdlOperation::Reindex, &MaintenanceOptions::new(), &whole),
            ["REINDEX"]
        );
        let schema = MaintenanceTarget {
            database: None,
            schema: Some("auth".to_owned()),
            table: None,
        };
        assert!(matches!(
            plan_maintenance(&d, DdlOperation::Reindex, &MaintenanceOptions::new(), &schema),
            Err(BuildDdlError::Unsupported(DdlOperation::Reindex))
        ));
    }

    #[test]
    fn a_table_named_like_a_collation_or_a_schema_is_spelled_in_main() {
        let d = dialect();
        let nocase = MaintenanceTarget {
            database: None,
            schema: None,
            table: Some("nocase".to_owned()),
        };
        assert_eq!(
            sql(&d, DdlOperation::Reindex, &MaintenanceOptions::new(), &nocase),
            ["REINDEX \"main\".\"nocase\""]
        );
        let temp = MaintenanceTarget {
            database: None,
            schema: None,
            table: Some("temp".to_owned()),
        };
        assert_eq!(
            sql(&d, DdlOperation::Analyze, &MaintenanceOptions::new(), &temp),
            ["ANALYZE \"main\".\"temp\""]
        );
    }

    #[test]
    fn vacuum_names_the_attached_file_a_row_lives_in() {
        let d = dialect();
        assert_eq!(
            sql(
                &d,
                DdlOperation::Vacuum,
                &MaintenanceOptions::new(),
                &table(Some("auth"))
            ),
            ["VACUUM \"auth\""]
        );
    }

    #[test]
    fn the_integrity_check_names_the_attached_file_it_checks() {
        let d = dialect();
        let whole = MaintenanceTarget::default();
        assert_eq!(
            sql(&d, DdlOperation::IntegrityCheck, &MaintenanceOptions::new(), &whole),
            ["PRAGMA integrity_check"]
        );
        let attached = MaintenanceTarget {
            database: None,
            schema: Some("auth".to_owned()),
            table: None,
        };
        assert_eq!(
            sql(&d, DdlOperation::IntegrityCheck, &MaintenanceOptions::new(), &attached),
            ["PRAGMA \"auth\".integrity_check"]
        );
    }

    #[test]
    fn an_option_is_refused_before_the_statement() {
        let d = dialect();
        assert!(matches!(
            plan_maintenance(&d, DdlOperation::Vacuum, &options(&[("full", "true")]), &table(None)),
            Err(BuildDdlError::InvalidMaintenanceOption { key, .. }) if key == "full"
        ));
    }

    #[test]
    fn the_plan_is_ordinary_schema_sql() {
        let d = dialect();
        let plan = plan_maintenance(&d, DdlOperation::Vacuum, &MaintenanceOptions::new(), &table(None))
            .expect("the operation plans");
        assert_eq!(plan.kind, WriteKind::SchemaChanges);
    }

    #[test]
    fn a_libsql_server_is_offered_only_what_it_runs() {
        let dialect = SqliteDialect::libsql_server(SqliteVersion::new(3, 45, 1));
        let offered: Vec<DdlOperation> = operations(dialect.host())
            .into_iter()
            .map(|operation| operation.operation)
            .collect();

        assert_eq!(offered, [DdlOperation::Reindex, DdlOperation::IntegrityCheck]);
        assert_eq!(
            plan(
                &dialect,
                DdlOperation::Vacuum,
                &MaintenanceOptions::default(),
                &table(None)
            )
            .err(),
            Some(BuildDdlError::Unsupported(DdlOperation::Vacuum))
        );
    }
}
