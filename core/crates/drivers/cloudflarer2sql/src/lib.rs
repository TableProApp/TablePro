//! The Cloudflare R2 SQL driver: the R2 SQL HTTP API over the target's
//! transport.
//!
//! R2 SQL answers read-only queries against Apache Iceberg tables held in
//! an R2 bucket's data catalog. Each query is one POST to
//! `api.sql.cloudflarestorage.com`, carrying a bucket-scoped SQL string
//! and a Cloudflare API token, and the reply is one JSON envelope of at
//! most 10,000 rows. There are no writes, no transactions, no DDL and no
//! foreign keys, so the catalog is read through `SHOW NAMESPACES`,
//! `SHOW TABLES IN` and `DESCRIBE`, and the save and structure paths
//! refuse.
//!
//! The engine has no cancel of its own: a stopped statement drops its
//! HTTP request, and the server runs on to its own timeout
//! (`StatementStop::Abandon`).

mod capabilities;
mod catalog;
mod connection;
mod dialect;
mod driver;
mod editor_session;
mod endpoint;
mod errors;
mod http_client;
mod result;
mod value_map;
mod wire;

pub use dialect::CloudflareR2SqlDialect;
pub use driver::CloudflareR2SqlDriver;
