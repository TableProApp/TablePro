use crate::column::ColumnType;
use crate::value::{UndecodableReason, Value};

/// How an engine writes an array as text it also reads, such as
/// PostgreSQL's `{a,"b,c",NULL}`.
pub trait ArrayTextDialect {
    fn format_array(&self, elements: &[Value], column: &ColumnType) -> Result<String, UndecodableReason>;

    /// The text of each element in `text`, whatever its dimension, `None`
    /// for a NULL one, and no list where `text` is not one whole array.
    fn array_elements(&self, text: &str, column: &ColumnType) -> Option<Vec<Option<String>>>;
}
