//! MySQL and MariaDB maintenance statements. Every statement names one
//! table, which the server's own grammar takes: neither flavor has a
//! form for the whole database, and CHECK TABLE is the one operation a
//! view takes, where the server answers one row per check.

use tablepro_core::ddl::{
    BuildDdlError, DdlOperation, DdlPlan, MaintenanceInfo, MaintenanceKind, MaintenanceOption, MaintenanceOptions,
    MaintenanceScope, MaintenanceTarget, checked_options, target_table,
};
use tablepro_core::dialect::SqlDialect;

use crate::dialect::MySqlDialect;

const TABLE_KINDS: &[MaintenanceKind] = &[MaintenanceKind::Table, MaintenanceKind::PartitionedTable];

/// CHECK TABLE answers for a view too, where the server reports what it
/// found instead of doing work the view cannot take.
const CHECK_KINDS: &[MaintenanceKind] = &[
    MaintenanceKind::Table,
    MaintenanceKind::PartitionedTable,
    MaintenanceKind::View,
];

/// The check modes the server's grammar spells, in the order the UI
/// offers them. MEDIUM is the server's own default.
const CHECK_MODES: &[&str] = &["QUICK", "FAST", "MEDIUM", "EXTENDED", "CHANGED"];

pub(crate) fn operations() -> Vec<MaintenanceInfo> {
    vec![
        MaintenanceInfo {
            operation: DdlOperation::Optimize,
            scope: MaintenanceScope::Object,
            applies_to: TABLE_KINDS,
            options: Vec::new(),
        },
        MaintenanceInfo {
            operation: DdlOperation::Analyze,
            scope: MaintenanceScope::Object,
            applies_to: TABLE_KINDS,
            options: Vec::new(),
        },
        MaintenanceInfo {
            operation: DdlOperation::Check,
            scope: MaintenanceScope::Object,
            applies_to: CHECK_KINDS,
            options: vec![MaintenanceOption {
                key: "mode",
                choices: Some(CHECK_MODES),
                default: "MEDIUM",
            }],
        },
        MaintenanceInfo {
            operation: DdlOperation::Repair,
            scope: MaintenanceScope::Object,
            applies_to: TABLE_KINDS,
            options: Vec::new(),
        },
    ]
}

pub(crate) fn plan(
    dialect: &MySqlDialect,
    operation: DdlOperation,
    options: &MaintenanceOptions,
    target: &MaintenanceTarget,
) -> Result<DdlPlan, BuildDdlError> {
    let info = operations()
        .into_iter()
        .find(|offered| offered.operation == operation)
        .ok_or(BuildDdlError::Unsupported(operation))?;
    let values = checked_options(operation, &info, options)?;
    // The database travels in the TableRef schema slot, as every
    // statement the dialect writes does.
    let table = target_table(target).ok_or(BuildDdlError::Unsupported(operation))?;
    let qualified = dialect.qualify(&table);
    let sql = match operation {
        DdlOperation::Optimize => format!("OPTIMIZE TABLE {qualified}"),
        DdlOperation::Analyze => format!("ANALYZE TABLE {qualified}"),
        DdlOperation::Check => {
            let mode = values
                .iter()
                .find(|(key, _)| *key == "mode")
                .map(|(_, value)| value.as_str())
                .unwrap_or("MEDIUM");
            format!("CHECK TABLE {qualified} {mode}")
        }
        DdlOperation::Repair => format!("REPAIR TABLE {qualified}"),
        _ => return Err(BuildDdlError::Unsupported(operation)),
    };
    Ok(DdlPlan::from_sql([sql]))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use tablepro_core::ddl::{MaintenanceOptions, MaintenanceTarget, plan_maintenance};
    use tablepro_core::dialect::SqlDialect as _;
    use tablepro_core::{ServerInfo, WriteKind};

    use crate::dialect::MySqlDialect;
    use crate::flavour::MySqlFlavour;

    use super::*;

    fn dialect(flavour: MySqlFlavour) -> MySqlDialect {
        MySqlDialect::new(flavour, &ServerInfo::new("MySQL", "8.4.3", 8, 4, 3))
    }

    fn options(pairs: &[(&str, &str)]) -> MaintenanceOptions {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    fn sql(
        dialect: &MySqlDialect,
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
            database: Some("shop".to_owned()),
            schema: Some("shop".to_owned()),
            table: Some("orders".to_owned()),
        }
    }

    #[test]
    fn every_statement_names_one_qualified_table() {
        let d = dialect(MySqlFlavour::MySql);
        assert_eq!(
            sql(&d, DdlOperation::Optimize, &MaintenanceOptions::new(), &table()),
            ["OPTIMIZE TABLE `shop`.`orders`"]
        );
        assert_eq!(
            sql(&d, DdlOperation::Analyze, &MaintenanceOptions::new(), &table()),
            ["ANALYZE TABLE `shop`.`orders`"]
        );
        assert_eq!(
            sql(&d, DdlOperation::Repair, &MaintenanceOptions::new(), &table()),
            ["REPAIR TABLE `shop`.`orders`"]
        );
    }

    #[test]
    fn check_takes_the_mode_the_options_name() {
        let d = dialect(MySqlFlavour::MySql);
        assert_eq!(
            sql(&d, DdlOperation::Check, &MaintenanceOptions::new(), &table()),
            ["CHECK TABLE `shop`.`orders` MEDIUM"]
        );
        assert_eq!(
            sql(&d, DdlOperation::Check, &options(&[("mode", "QUICK")]), &table()),
            ["CHECK TABLE `shop`.`orders` QUICK"]
        );
    }

    #[test]
    fn a_mode_outside_the_choices_is_refused() {
        let d = dialect(MySqlFlavour::MySql);
        assert!(matches!(
            plan_maintenance(&d, DdlOperation::Check, &options(&[("mode", "SLOW")]), &table()),
            Err(BuildDdlError::InvalidMaintenanceOption { key, value, .. }) if key == "mode" && value == "SLOW"
        ));
    }

    #[test]
    fn maria_takes_the_same_statements() {
        let d = dialect(MySqlFlavour::MariaDb);
        assert_eq!(
            sql(&d, DdlOperation::Optimize, &MaintenanceOptions::new(), &table()),
            ["OPTIMIZE TABLE `shop`.`orders`"]
        );
    }

    #[test]
    fn there_is_no_whole_database_form() {
        let d = dialect(MySqlFlavour::MySql);
        let whole = MaintenanceTarget::default();
        for operation in [DdlOperation::Optimize, DdlOperation::Analyze, DdlOperation::Repair] {
            assert!(matches!(
                plan_maintenance(&d, operation, &MaintenanceOptions::new(), &whole),
                Err(BuildDdlError::Unsupported(op)) if op == operation
            ));
        }
    }

    #[test]
    fn an_unknown_option_is_refused_before_the_statement() {
        let d = dialect(MySqlFlavour::MySql);
        assert!(matches!(
            plan_maintenance(&d, DdlOperation::Optimize, &options(&[("full", "true")]), &table()),
            Err(BuildDdlError::InvalidMaintenanceOption { key, .. }) if key == "full"
        ));
    }

    #[test]
    fn the_plan_is_ordinary_schema_sql() {
        let d = dialect(MySqlFlavour::MySql);
        let plan = plan_maintenance(&d, DdlOperation::Optimize, &MaintenanceOptions::new(), &table())
            .expect("the operation plans");
        assert_eq!(plan.kind, WriteKind::SchemaChanges);
    }
}
