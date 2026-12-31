//! The SurrealDB driver: SurrealQL over the HTTP JSON-RPC endpoint,
//! reached through the target's transport with hyper on rustls and
//! aws-lc-rs, as the libSQL driver reaches its server.
//!
//! A namespace is a schema and a table a table: a table opens in a table
//! tab, its fields as columns, read and written through the SurrealQL
//! `tablepro_core::document` builds. The editor takes SurrealQL. The
//! official `surrealdb` crate is not used: it carries embedded engines,
//! dials by URL so an SSH forward cannot hand it a stream, and does TLS
//! on ring rather than aws-lc-rs (see `docs/drivers/surrealdb.md`).

#![expect(dead_code, reason = "first pass; cancel_grace is wired as stop handling lands")]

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
mod execute;
mod rows;
mod rpc;
mod scope;
mod server_version;
mod stream_read;
mod value;
mod write_batch;

pub use dialect::SurrealDialect;
pub use driver::SurrealDriver;
