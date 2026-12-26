//! PostgreSQL maintenance statements, in the forms the server's
//! grammar takes. What each operation names was probed against a
//! PostgreSQL 17 server: VACUUM on a view runs nothing and answers
//! with a WARNING and the success tag VACUUM, and REINDEX on one fails
//! outright, so neither is offered on a view, while ANALYZE on a
//! foreign table writes the statistics its wrapper samples, so that
//! one is.

use tablepro_core::ddl::{
    BuildDdlError, CatalogOption, DdlOperation, DdlPlan, MaintenanceInfo, MaintenanceKind, MaintenanceOption,
    MaintenanceOptions, MaintenanceScope, MaintenanceTarget, catalog_name, checked_options, target_table, toggle,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::TableRef;

use crate::dialect::PgDialect;

/// The `server_version_num` of the release that took REINDEX's
/// parenthesised options.
const RELEASE_9_5: u32 = 9_05_00;
/// The release that made `REINDEX DATABASE CONCURRENTLY` legal, named.
const RELEASE_12: u32 = 12_00_00;
// Before 14, REINDEX on a partitioned table warns, skips it and answers success.
const RELEASE_14: u32 = 14_00_00;
/// The release that made the database name optional there.
const RELEASE_16: u32 = 16_00_00;

const TABLE_LIKE: &[MaintenanceKind] = &[
    MaintenanceKind::Table,
    MaintenanceKind::PartitionedTable,
    MaintenanceKind::MaterializedView,
];

const ANALYZE_KINDS: &[MaintenanceKind] = &[
    MaintenanceKind::Table,
    MaintenanceKind::PartitionedTable,
    MaintenanceKind::MaterializedView,
    MaintenanceKind::ForeignTable,
];

const REINDEX_KINDS_BEFORE_14: &[MaintenanceKind] = &[MaintenanceKind::Table, MaintenanceKind::MaterializedView];

/// CLUSTER parses on a partitioned table but can never succeed there:
/// `ALTER TABLE` refuses to mark a partitioned table's index clustered.
const CLUSTER_KINDS: &[MaintenanceKind] = &[MaintenanceKind::Table, MaintenanceKind::MaterializedView];

fn toggle_option(key: &'static str) -> MaintenanceOption {
    MaintenanceOption {
        key,
        choices: None,
        default: "false",
    }
}

/// CockroachDB vacuums and compacts by itself and has no statement for
/// it, and its ANALYZE takes one table.
fn cockroach_operations() -> Vec<MaintenanceInfo> {
    vec![MaintenanceInfo {
        operation: DdlOperation::Analyze,
        scope: MaintenanceScope::Object,
        applies_to: &[MaintenanceKind::Table, MaintenanceKind::MaterializedView],
        options: Vec::new(),
    }]
}

/// The operations this server release offers, also what the planner
/// refuses by, so an option only appears where the release reads it.
pub(crate) fn operations(dialect: &PgDialect) -> Vec<MaintenanceInfo> {
    if dialect.is_cockroach() {
        return cockroach_operations();
    }
    let version = dialect.server_version_num();
    let reindex_options = match version >= RELEASE_9_5 {
        true => vec![toggle_option("verbose")],
        false => Vec::new(),
    };
    let reindex_kinds = match version >= RELEASE_14 {
        true => TABLE_LIKE,
        false => REINDEX_KINDS_BEFORE_14,
    };
    vec![
        MaintenanceInfo {
            operation: DdlOperation::Vacuum,
            scope: MaintenanceScope::ObjectOrDatabase,
            applies_to: TABLE_LIKE,
            options: vec![
                toggle_option("full"),
                toggle_option("analyze"),
                toggle_option("verbose"),
            ],
        },
        MaintenanceInfo {
            operation: DdlOperation::Analyze,
            scope: MaintenanceScope::ObjectOrDatabase,
            applies_to: ANALYZE_KINDS,
            options: Vec::new(),
        },
        MaintenanceInfo {
            operation: DdlOperation::Reindex,
            scope: MaintenanceScope::ObjectOrDatabase,
            applies_to: reindex_kinds,
            options: reindex_options,
        },
        MaintenanceInfo {
            operation: DdlOperation::Cluster,
            scope: MaintenanceScope::Object,
            applies_to: CLUSTER_KINDS,
            options: Vec::new(),
        },
    ]
}

pub(crate) fn plan(
    dialect: &PgDialect,
    operation: DdlOperation,
    options: &MaintenanceOptions,
    target: &MaintenanceTarget,
) -> Result<DdlPlan, BuildDdlError> {
    let version = dialect.server_version_num();
    let info = operations(dialect)
        .into_iter()
        .find(|offered| offered.operation == operation)
        .ok_or(BuildDdlError::Unsupported(operation))?;
    let values = checked_options(operation, &info, options)?;
    let table = target_table(target);
    let sql = match operation {
        DdlOperation::Vacuum => vacuum(dialect, &values, target, table.as_ref()),
        DdlOperation::Analyze => analyze(dialect, target, table.as_ref()),
        DdlOperation::Reindex => reindex(dialect, &values, target, table.as_ref(), version),
        DdlOperation::Cluster => cluster(dialect, target, table.as_ref()),
        _ => return Err(BuildDdlError::Unsupported(operation)),
    }?;
    Ok(DdlPlan::from_sql([sql]))
}

/// The object name a statement names, or nothing for the whole
/// database. A target that names a schema alone names nothing: the
/// server has no per-schema form, and `ANALYZE "app"` would not mean
/// what a bare `ANALYZE` does.
fn spelled_object(
    dialect: &PgDialect,
    target: &MaintenanceTarget,
    table: Option<&TableRef>,
    operation: DdlOperation,
) -> Result<String, BuildDdlError> {
    match (target.schema.as_deref(), table) {
        (_, Some(table)) => Ok(format!(" {}", dialect.qualify(table))),
        (Some(_), None) => Err(BuildDdlError::Unsupported(operation)),
        (None, None) => Ok(String::new()),
    }
}

fn vacuum(
    dialect: &PgDialect,
    values: &[(&'static str, String)],
    target: &MaintenanceTarget,
    table: Option<&TableRef>,
) -> Result<String, BuildDdlError> {
    let spelled = spelled_object(dialect, target, table, DdlOperation::Vacuum)?;
    // The flags go in the order the grammar's own documents list them.
    let flags: Vec<&str> = [("full", "FULL"), ("analyze", "ANALYZE"), ("verbose", "VERBOSE")]
        .into_iter()
        .filter(|(key, _)| toggle(values, key))
        .map(|(_, word)| word)
        .collect();
    Ok(match flags.is_empty() {
        true => format!("VACUUM{spelled}"),
        false => format!("VACUUM ({}){spelled}", flags.join(", ")),
    })
}

fn analyze(dialect: &PgDialect, target: &MaintenanceTarget, table: Option<&TableRef>) -> Result<String, BuildDdlError> {
    let spelled = spelled_object(dialect, target, table, DdlOperation::Analyze)?;
    Ok(format!("ANALYZE{spelled}"))
}

fn reindex(
    dialect: &PgDialect,
    values: &[(&'static str, String)],
    target: &MaintenanceTarget,
    table: Option<&TableRef>,
    version: u32,
) -> Result<String, BuildDdlError> {
    if let Some(table) = table {
        let verbose = match toggle(values, "verbose") {
            true => "(VERBOSE) ",
            false => "",
        };
        return Ok(format!("REINDEX {verbose}TABLE {}", dialect.qualify(table)));
    }
    if target.schema.is_some() {
        return Err(BuildDdlError::Unsupported(DdlOperation::Reindex));
    }
    // CONCURRENTLY is not a choice the run makes: a plain whole-database
    // REINDEX takes locks no user asked for. From 16 the name is
    // optional and the statement names none, since the run always
    // reindexes the database it is connected to.
    match version {
        _ if version >= RELEASE_16 => Ok("REINDEX DATABASE CONCURRENTLY".to_owned()),
        _ => {
            let database = target
                .database
                .as_deref()
                .ok_or(BuildDdlError::Unsupported(DdlOperation::Reindex))?;
            let name = dialect.quote_identifier(catalog_name(CatalogOption::Name, database)?);
            let concurrently = match version >= RELEASE_12 {
                true => " CONCURRENTLY",
                false => "",
            };
            Ok(format!("REINDEX DATABASE{concurrently} {name}"))
        }
    }
}

fn cluster(
    dialect: &PgDialect,
    _target: &MaintenanceTarget,
    table: Option<&TableRef>,
) -> Result<String, BuildDdlError> {
    match table {
        // CLUSTER has no whole-database form, and a schema alone is not
        // one either.
        Some(table) => Ok(format!("CLUSTER {}", dialect.qualify(table))),
        None => Err(BuildDdlError::Unsupported(DdlOperation::Cluster)),
    }
}

#[cfg(test)]
mod tests {

    use tablepro_core::ddl::{MaintenanceOptions, MaintenanceTarget, plan_maintenance};
    use tablepro_core::{ServerInfo, WriteKind};

    use crate::dialect::PgDialect;

    use super::*;

    fn dialect(version: &str, major: u32, minor: u32, patch: u32) -> PgDialect {
        PgDialect::new(&ServerInfo::new("PostgreSQL", version, major, minor, patch))
    }

    #[test]
    fn cockroachdb_analyzes_one_table_and_has_no_other_maintenance() {
        let cockroach = PgDialect::new(&ServerInfo::new("CockroachDB", "CockroachDB CCL v26.4.3", 26, 4, 3));
        let offered = operations(&cockroach);

        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].operation, DdlOperation::Analyze);
        assert_eq!(offered[0].scope, MaintenanceScope::Object);
    }

    fn options(pairs: &[(&str, &str)]) -> MaintenanceOptions {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    fn sql(
        dialect: &PgDialect,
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

    fn table() -> MaintenanceTarget {
        MaintenanceTarget {
            database: Some("app".to_owned()),
            schema: Some("public".to_owned()),
            table: Some("orders".to_owned()),
        }
    }

    #[test]
    fn vacuum_names_the_flags_the_options_set() {
        let d = dialect("18.0", 18, 0, 0);
        assert_eq!(
            sql(&d, DdlOperation::Vacuum, &options(&[("analyze", "true")]), &table()),
            ["VACUUM (ANALYZE) \"public\".\"orders\""]
        );
        assert_eq!(
            sql(
                &d,
                DdlOperation::Vacuum,
                &options(&[("full", "true"), ("analyze", "true"), ("verbose", "true")]),
                &table()
            ),
            ["VACUUM (FULL, ANALYZE, VERBOSE) \"public\".\"orders\""]
        );
        assert_eq!(
            sql(&d, DdlOperation::Vacuum, &MaintenanceOptions::new(), &table()),
            ["VACUUM \"public\".\"orders\""]
        );
    }

    #[test]
    fn vacuum_without_an_object_runs_for_the_database() {
        let d = dialect("18.0", 18, 0, 0);
        let whole = MaintenanceTarget {
            database: Some("app".to_owned()),
            schema: None,
            table: None,
        };
        assert_eq!(
            sql(&d, DdlOperation::Vacuum, &MaintenanceOptions::new(), &whole),
            ["VACUUM"]
        );
    }

    #[test]
    fn a_schema_alone_names_nothing_to_vacuum() {
        let d = dialect("18.0", 18, 0, 0);
        let schema = MaintenanceTarget {
            database: Some("app".to_owned()),
            schema: Some("public".to_owned()),
            table: None,
        };
        assert!(matches!(
            plan_maintenance(&d, DdlOperation::Vacuum, &MaintenanceOptions::new(), &schema),
            Err(BuildDdlError::Unsupported(DdlOperation::Vacuum))
        ));
    }

    #[test]
    fn analyze_names_a_foreign_table_too() {
        let d = dialect("18.0", 18, 0, 0);
        assert_eq!(
            sql(&d, DdlOperation::Analyze, &MaintenanceOptions::new(), &table()),
            ["ANALYZE \"public\".\"orders\""]
        );
        let whole = MaintenanceTarget::default();
        assert_eq!(
            sql(&d, DdlOperation::Analyze, &MaintenanceOptions::new(), &whole),
            ["ANALYZE"]
        );
    }

    #[test]
    fn reindex_spells_verbose_only_where_the_option_was_set() {
        let d = dialect("18.0", 18, 0, 0);
        assert_eq!(
            sql(&d, DdlOperation::Reindex, &options(&[("verbose", "true")]), &table()),
            ["REINDEX (VERBOSE) TABLE \"public\".\"orders\""]
        );
        assert_eq!(
            sql(&d, DdlOperation::Reindex, &MaintenanceOptions::new(), &table()),
            ["REINDEX TABLE \"public\".\"orders\""]
        );
    }

    #[test]
    fn reindex_the_database_is_concurrent_where_the_release_takes_it() {
        let whole = MaintenanceTarget {
            database: Some("app".to_owned()),
            schema: None,
            table: None,
        };
        let empty = MaintenanceOptions::new();
        let sixteen = dialect("16.2", 16, 2, 0);
        assert_eq!(
            sql(&sixteen, DdlOperation::Reindex, &empty, &whole),
            ["REINDEX DATABASE CONCURRENTLY"]
        );
        let twelve = dialect("12.9", 12, 0, 9);
        assert_eq!(
            sql(&twelve, DdlOperation::Reindex, &empty, &whole),
            ["REINDEX DATABASE CONCURRENTLY \"app\""]
        );
        let eleven = dialect("11.22", 11, 0, 22);
        assert_eq!(
            sql(&eleven, DdlOperation::Reindex, &empty, &whole),
            ["REINDEX DATABASE \"app\""]
        );
    }

    #[test]
    fn verbose_before_9_5_is_no_option_at_all() {
        let d = dialect("9.4.26", 9, 4, 26);
        assert!(matches!(
            plan_maintenance(&d, DdlOperation::Reindex, &options(&[("verbose", "true")]), &table()),
            Err(BuildDdlError::InvalidMaintenanceOption { key, .. }) if key == "verbose"
        ));
        assert_eq!(
            sql(&d, DdlOperation::Reindex, &MaintenanceOptions::new(), &table()),
            ["REINDEX TABLE \"public\".\"orders\""]
        );
    }

    #[test]
    fn reindex_is_offered_on_a_partitioned_table_from_14() {
        let reindex_kinds = |major| {
            operations(&dialect("", major, 0, 0))
                .into_iter()
                .find(|info| info.operation == DdlOperation::Reindex)
                .expect("REINDEX is offered")
                .applies_to
        };
        assert!(!reindex_kinds(13).contains(&MaintenanceKind::PartitionedTable));
        assert!(reindex_kinds(13).contains(&MaintenanceKind::Table));
        assert!(reindex_kinds(14).contains(&MaintenanceKind::PartitionedTable));
    }

    #[test]
    fn cluster_names_one_table_and_nothing_else() {
        let d = dialect("18.0", 18, 0, 0);
        assert_eq!(
            sql(&d, DdlOperation::Cluster, &MaintenanceOptions::new(), &table()),
            ["CLUSTER \"public\".\"orders\""]
        );
        let whole = MaintenanceTarget::default();
        assert!(matches!(
            plan_maintenance(&d, DdlOperation::Cluster, &MaintenanceOptions::new(), &whole),
            Err(BuildDdlError::Unsupported(DdlOperation::Cluster))
        ));
    }

    #[test]
    fn an_operation_the_engine_does_not_offer_is_refused() {
        let d = dialect("18.0", 18, 0, 0);
        assert!(matches!(
            plan_maintenance(&d, DdlOperation::Optimize, &MaintenanceOptions::new(), &table()),
            Err(BuildDdlError::Unsupported(DdlOperation::Optimize))
        ));
        assert!(matches!(
            plan_maintenance(&d, DdlOperation::IntegrityCheck, &MaintenanceOptions::new(), &table()),
            Err(BuildDdlError::Unsupported(DdlOperation::IntegrityCheck))
        ));
    }

    #[test]
    fn an_option_the_operation_does_not_take_is_refused() {
        let d = dialect("18.0", 18, 0, 0);
        assert!(matches!(
            plan_maintenance(&d, DdlOperation::Vacuum, &options(&[("mode", "QUICK")]), &table()),
            Err(BuildDdlError::InvalidMaintenanceOption { key, value, .. }) if key == "mode" && value == "QUICK"
        ));
        assert!(matches!(
            plan_maintenance(&d, DdlOperation::Vacuum, &options(&[("full", "yes")]), &table()),
            Err(BuildDdlError::InvalidMaintenanceOption { key, value, .. }) if key == "full" && value == "yes"
        ));
    }

    #[test]
    fn the_plan_is_ordinary_schema_sql() {
        let d = dialect("18.0", 18, 0, 0);
        let plan = plan_maintenance(&d, DdlOperation::Vacuum, &MaintenanceOptions::new(), &table())
            .expect("the operation plans");
        assert_eq!(plan.kind, WriteKind::SchemaChanges);
    }
}
