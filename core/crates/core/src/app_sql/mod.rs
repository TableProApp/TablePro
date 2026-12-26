// SQL for an app that keeps its own model of cells, filters and row changes: a cell is NULL, text or bytes, and a type
// is the name the engine gives it.

mod error;
mod parameter;
mod placeholders;

pub use error::AppSqlError;
pub use parameter::{AppParameter, AppValue, AppValueKind};
pub use placeholders::fill_placeholders;
