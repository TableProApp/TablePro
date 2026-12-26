use crate::meta::EngineRowIdPart;

/// Where a page's row key lives in the columns it selected.
///
/// A key made of real columns is read from the visible ones, or from the
/// hidden column that holds its exact value. An engine row id is
/// projected after the visible columns, so the grid never sees it.
#[derive(Debug, Clone, PartialEq)]
pub enum RowKeyLayout {
    /// Positions in the columns the query returned, in key order.
    Columns(Vec<usize>),
    EngineRowId {
        /// Where the hidden columns start, which is the visible count.
        first_hidden: usize,
        parts: &'static [EngineRowIdPart],
    },
    /// Nothing names a row, so the grid is read-only.
    ReadOnly,
}

impl RowKeyLayout {
    pub fn is_read_only(&self) -> bool {
        matches!(self, Self::ReadOnly)
    }
}
