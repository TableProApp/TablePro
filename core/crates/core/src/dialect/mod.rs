//! How one engine spells SQL, and what goes wrong when a value cannot
//! become SQL. Each driver crate implements `SqlDialect` for its engine.

mod bind_error;
mod bind_target;
mod database_layout;
mod dialect_capabilities;
mod insert_batch_limits;
mod keyset_direction;
mod like_form;
mod literal_error;
mod placeholder;
mod sql_dialect;
mod table_paging;
#[cfg(test)]
mod test_dialect;

pub use bind_error::BindError;
pub use bind_target::BindTarget;
pub use database_layout::DatabaseLayout;
pub use dialect_capabilities::{DialectCapabilities, InsertConflict};
pub use insert_batch_limits::InsertBatchLimits;
pub use keyset_direction::KeysetDirection;
pub(crate) use like_form::find_text;
pub use like_form::{LikeCase, LikeForm, LongTextSearch, TextPlace, TextSearch};
pub use literal_error::LiteralError;
pub use placeholder::Placeholder;
pub use sql_dialect::SqlDialect;
pub use table_paging::TablePaging;
#[cfg(test)]
pub(crate) use test_dialect::{RecordedTarget, TestDialect, TestMarkers};
