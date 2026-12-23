use tablepro_core::TableRef;

use crate::conformance::ConformanceEngine;

/// An engine that can fill a table with a million rows in seconds, for
/// the case that pages through one and exports it.
pub trait LargeTableEngine: ConformanceEngine {
    /// The `tracing` target the driver's pool reports a server that did
    /// not answer its ping under, as `ping_ms`, and the login that
    /// followed as `login_ms`. `None` for a driver that reports neither:
    /// each of its pages then counts in full.
    fn pool_stall_target(&self) -> Option<&'static str> {
        None
    }

    /// Statements that fill the empty scratch `table` with `rows` rows:
    /// `id` from 1 to `rows`, and `label` the id left-padded with zeros
    /// to `label_width` characters. They run as one schema-change batch,
    /// which no statement timeout stops.
    fn fill_scratch_table_sql(&self, table: &TableRef, rows: u64, label_width: usize) -> Vec<String>;
}
