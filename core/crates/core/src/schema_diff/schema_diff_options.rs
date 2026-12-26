/// Differences that do not count. Each is on by default, since what it
/// covers drifts between environments by design.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SchemaDiffOptions {
    pub ignore_identifier_case: bool,
    pub ignore_column_order: bool,
    pub ignore_comments: bool,
    /// Character sets as well as collations.
    pub ignore_collation: bool,
    pub ignore_auto_increment_seed: bool,
}

impl Default for SchemaDiffOptions {
    fn default() -> Self {
        Self {
            ignore_identifier_case: true,
            ignore_column_order: true,
            ignore_comments: true,
            ignore_collation: true,
            ignore_auto_increment_seed: true,
        }
    }
}
