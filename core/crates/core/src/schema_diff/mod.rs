//! Schema-level diffing and sync planning over table definitions.
//!
//! Compares two sets of `TableDefinition` values by reusing `diff_table`,
//! normalizes cross-schema foreign keys, matches indexes and foreign keys
//! structurally, and orders create, drop, and alter steps through `DdlDialect`.

mod diff;
mod plan;

#[cfg(test)]
mod tests;

pub use diff::{SchemaDiff, SchemaDiffOptions, TableDiff, TableDiffStatus, diff_schemas};
pub use plan::{SchemaSyncPlan, TableDestructiveChange, TableSyncAction, TableSyncStep, plan_schema_sync};
