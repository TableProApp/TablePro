use crate::column::{ColumnKind, ColumnType};
use crate::value::{UndecodableReason, Value};

use super::EditParseError;

/// How an engine writes an array as text it also reads, such as
/// PostgreSQL's `{a,"b,c",NULL}`.
pub trait ArrayTextDialect {
    fn edits_arrays_of(&self, _element: &ColumnKind) -> bool {
        true
    }

    fn format_array(&self, elements: &[Value], column: &ColumnType) -> Result<String, UndecodableReason>;

    // `InvalidArray` where `text` is not one whole array, else why an element would not be stored as typed.
    fn read_array(&self, text: &str, column: &ColumnType) -> Result<Value, EditParseError>;
}
