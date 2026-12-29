use crate::column::ColumnType;
use crate::value::{UndecodableReason, Value};

use super::EditParseError;

/// Text form of an array as one engine prints and reads it back, such as
/// PostgreSQL's `{a,"b,c",NULL}`.
pub trait ArrayTextDialect: Send + Sync {
    /// Format an array's elements into the engine's literal text form.
    fn format_array(&self, elements: &[Value], column: &ColumnType) -> Result<String, UndecodableReason>;

    /// Parse the engine's array text form into a typed `Value::Array`.
    fn parse_array(&self, text: &str, column: &ColumnType) -> Result<Value, EditParseError>;
}
