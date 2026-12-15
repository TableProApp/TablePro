//! Maintenance operations: the vacuum, analyze, reindex and repair
//! statements an engine offers on what it already holds, planned the
//! way its catalog operations are.
//!
//! An operation is offered with the kinds of object it acts on and the
//! options it takes, so an app lists what the engine does and refuses
//! the rest before the server sees it. PostgreSQL answers VACUUM on a
//! view with a WARNING and the success tag VACUUM, and REINDEX on one
//! fails outright, which is why a view is named only where the engine
//! does real work on one: an operation offered on every row is how the
//! server's skipped work read as done.

use std::collections::HashMap;

use super::{BuildDdlError, DdlDialect, DdlOperation, DdlPlan};
use crate::meta::TableRef;

/// Where an operation can act. The row an operation is offered from is
/// only where it is reached from: a database-scope operation reads no
/// object, which is how SQLite's whole-file VACUUM stays reachable from
/// any table row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaintenanceScope {
    /// Names one object, and only that: the engine has no form for the
    /// whole database.
    Object,
    /// Names one object, or runs for the whole database when the target
    /// names none.
    ObjectOrDatabase,
    /// Never names an object, whose name the caller passes is dropped.
    /// A schema still picks which attached database it acts on, where
    /// the engine attaches several, as SQLite does.
    Database,
}

/// The kind of object an operation acts on. An app filters what it
/// offers by the kind of the row the menu opened on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaintenanceKind {
    Table,
    PartitionedTable,
    MaterializedView,
    ForeignTable,
    View,
}

/// One value an operation takes for the run. A `choices` of `None` is a
/// toggle, which holds `true` or `false`; a list is the only values the
/// statement can spell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaintenanceOption {
    pub key: &'static str,
    pub choices: Option<&'static [&'static str]>,
    pub default: &'static str,
}

/// What an engine offers for one operation: where it acts, the kinds it
/// acts on, and the options the run may set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaintenanceInfo {
    pub operation: DdlOperation,
    pub scope: MaintenanceScope,
    pub applies_to: &'static [MaintenanceKind],
    pub options: Vec<MaintenanceOption>,
}

/// The object a run names. A `table` with no `schema` is the dialect's
/// own default schema; a `schema` alone names a whole schema where the
/// engine has a form for one, and `database` the one the run acts for
/// where the engine needs it named.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MaintenanceTarget {
    pub database: Option<String>,
    pub schema: Option<String>,
    pub table: Option<String>,
}

/// The values a run sends, keyed by the option key. Every key and value
/// is checked against what the operation declares before any statement
/// is built, so a caller outside the app cannot interpolate one into
/// the SQL.
pub type MaintenanceOptions = HashMap<String, String>;

/// The values an operation holds for the run, in the order its options
/// are declared: the value sent, else the declared default. A key the
/// operation does not declare, a value its choices do not name, and a
/// toggle that holds neither `true` nor `false` are refused.
pub fn checked_options(
    operation: DdlOperation,
    info: &MaintenanceInfo,
    options: &MaintenanceOptions,
) -> Result<Vec<(&'static str, String)>, BuildDdlError> {
    for (key, value) in options {
        if !info.options.iter().any(|option| option.key == key) {
            return Err(BuildDdlError::InvalidMaintenanceOption {
                operation,
                key: key.clone(),
                value: value.clone(),
            });
        }
    }
    let mut values = Vec::new();
    for declared in &info.options {
        let value = options.get(declared.key).map_or(declared.default, |sent| sent.as_str());
        let refused = |value: &str| BuildDdlError::InvalidMaintenanceOption {
            operation,
            key: declared.key.to_owned(),
            value: value.to_owned(),
        };
        match declared.choices {
            Some(choices) if !choices.contains(&value) => return Err(refused(value)),
            None if value != "true" && value != "false" => return Err(refused(value)),
            _ => {}
        }
        values.push((declared.key, value.to_owned()));
    }
    Ok(values)
}

/// Whether a boolean option holds true for the run.
pub fn toggle(values: &[(&'static str, String)], key: &str) -> bool {
    values
        .iter()
        .find(|(declared, _)| *declared == key)
        .is_some_and(|(_, value)| value == "true")
}

/// The table the target names, as the dialect qualifies it. `None` when
/// the target names no table. An empty schema is no schema, the way the
/// catalog's own reads treat it.
pub fn target_table(target: &MaintenanceTarget) -> Option<TableRef> {
    let table = target.table.as_deref()?;
    let schema = target.schema.clone().filter(|schema| !schema.is_empty());
    Some(TableRef::new(schema, table))
}

/// The statements one maintenance operation runs, through the
/// dialect's own planner. Every dialect refuses what it does not offer.
pub fn plan_maintenance(
    dialect: &dyn DdlDialect,
    operation: DdlOperation,
    options: &MaintenanceOptions,
    target: &MaintenanceTarget,
) -> Result<DdlPlan, BuildDdlError> {
    dialect.plan_maintenance(operation, options, target)
}
