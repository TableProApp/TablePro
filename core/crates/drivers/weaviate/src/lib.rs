//! The Weaviate driver: the REST and GraphQL API over HTTP, every
//! request dialled through the target's transport so an SSH forward and
//! TLS behind it work the same as a direct route.
//!
//! Weaviate holds classes of objects. A class is a collection and opens
//! in a table tab, its properties as columns, with the object `id` as the
//! key and the stored vector as a last read-only column. The sidebar
//! lists one group (`default`) of collections, read from `/v1/schema`.
//! The editor takes GraphQL (`{ Get { ... } }`) and a REST console line
//! (`GET /v1/objects?class=Article`). Weaviate has no SQL: how a document
//! engine meets the contract is in `docs/adding-drivers.md`, Engines
//! without SQL.

mod capabilities;
mod catalog;
mod client;
mod connection;
mod dialect;
mod driver;
mod editor_run;
mod editor_session;
mod endpoint;
mod errors;
mod object;
mod read_write;
mod server_version;

pub use dialect::WeaviateDialect;
pub use driver::WeaviateDriver;
