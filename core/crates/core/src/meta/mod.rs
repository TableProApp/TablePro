//! What the catalogue says about a database: its schemas, its objects,
//! and how a row in a table can be named again after it was read.

mod database_tree;
mod index_info;
mod object_definition;
mod object_info;
mod page;
mod row_identity;
mod schema_info;
mod table_estimate;
mod table_info;
mod table_ref;
mod table_storage;

pub use database_tree::{DatabaseTreeEntry, order_database_tree};
pub use index_info::{IndexInfo, IndexKey};
pub use object_definition::{EditorRefusal, ObjectDefinition};
pub use object_info::{KeyKind, ObjectInfo, ObjectKind};
pub use page::{CtidWindow, HeapAddress, PageCost, PagePosition, PageStability, PagingState};
pub use row_identity::{EngineRowId, EngineRowIdPart, RowIdentity};
pub use schema_info::{ObjectScope, SchemaInfo};
pub use table_estimate::{RowCountEstimate, TableEstimate};
pub use table_info::TableInfo;
pub use table_ref::TableRef;
pub use table_storage::TableStorage;
