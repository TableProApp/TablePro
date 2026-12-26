//! What it takes to make one schema's tables like another's.
//!
//! `diff_schemas` compares the tables of two schemas read from servers of
//! one engine, and `plan_schema_sync` writes the statements that change
//! the target. Both work on table definitions, so views, triggers,
//! routines, types and the CHECK constraints a definition does not carry
//! are not compared, and a caller says so.
//!
//! The rules are the ones the macOS app compares by, and `ddl::diff_table`
//! and the engine's `DdlDialect` do the work they do for the structure tab.

mod compare;
mod pair;
mod restate;
mod schema_diff_note;
mod schema_diff_options;
mod schema_side;
mod schema_sync_plan;
mod sync_planner;
mod table_diff;

#[cfg(test)]
mod tests;

pub use schema_diff_note::{ColumnFacet, SchemaDiffNote};
pub use schema_diff_options::SchemaDiffOptions;
pub use schema_side::SchemaSide;
pub use schema_sync_plan::{RefusedTable, SchemaSyncPlan, SyncAction, SyncRefusal, SyncStep};
pub use sync_planner::plan_schema_sync;
pub use table_diff::{SchemaDiff, TableDiff, TableDiffStatus, UnreadableSide, diff_schemas};
