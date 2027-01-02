// SQL for an app that keeps its own model of cells, filters and row changes: a cell is NULL, text or bytes, and a type
// is the name the engine gives it.

mod browse;
mod error;
mod filter;
mod one_statement;
mod parameter;
mod placeholders;
mod row_writes;
mod script;
mod table_change;

pub use browse::{AppBrowse, AppSort, browse_sql, window_statement};
pub use error::{AppRowRefusal, AppSqlError};
pub use filter::{AppColumnKind, AppFilter, AppFilterOp, AppFilterRule};
pub(crate) use one_statement::ends_in_line_comment;
pub use one_statement::one_statement;
pub use parameter::{AppParameter, AppValue, AppValueKind};
pub use placeholders::fill_placeholders;
pub use row_writes::{AppCellInput, AppColumn, AppRowChange, AppRowEdit, AppRowWrite, row_writes};
pub use script::AppScript;
pub use table_change::{
    AppChangeRefusal, AppColumnDefinition, AppDefaultOnNull, AppIdentity, AppTableChange, column_definition_sql,
    foreign_key_definition_sql, plan_identity_restart, plan_table_change,
};
