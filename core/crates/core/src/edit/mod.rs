//! What the grid hands back when the user edits a row, and how the
//! text they typed becomes a value.

mod array_from_json;
mod array_text_dialect;
mod cell_expression;
mod cell_input;
mod edit_context;
mod edit_parse_error;
mod edit_text;
mod empty_input_meaning;
mod is_unchanged;
mod new_draft_cell;
mod parse_edit_text;
mod parse_literal_text;
mod result_target;
mod temporal_parts;

pub use array_from_json::array_from_json;
pub use array_text_dialect::ArrayTextDialect;
pub use cell_expression::{CellExpression, MomentKind, cell_expressions, typed_cell_expression};
pub use cell_input::CellInput;
pub use edit_context::EditContext;
pub use edit_parse_error::{ArrayForm, EditParseError, ReadOnlyReason};
pub use edit_text::{EditText, edit_text, edit_text_with, read_only_reason, read_only_reason_for};
pub use empty_input_meaning::{EmptyInputMeaning, empty_input_meaning};
pub use is_unchanged::is_unchanged;
pub use new_draft_cell::{new_draft_cell, read_cell};
pub use parse_edit_text::{parse_edit_text, parse_edit_text_with, refuse_rounding};
pub use parse_literal_text::{
    exact_double, parse_filter_text, parse_literal_text, parse_time_with_offset, parse_timestamp_with_offset,
    parse_untyped_number,
};
pub use result_target::{
    ResultLock, ResultSource, ResultTarget, parsed_origins, result_source, result_target, value_for_column,
};
pub use temporal_parts::{TemporalParts, temporal_parts};
