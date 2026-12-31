//! The Typesense driver: the search server's HTTP REST API, reached
//! through whatever transport the target carries.
//!
//! A collection is a table and a document a row: a collection opens in
//! the table tab, its schema fields as columns. Reads go through the
//! search and export endpoints and saves through the documents endpoint,
//! each value bound rather than written into a path. The editor takes the
//! request console's own language: an HTTP verb, a path and an optional
//! JSON body. Typesense signs every request with one API key and keeps no
//! session on the connection, so a direct route and an SSH forward reach
//! it the same way, the stream from the transport and TLS wrapped here.
//!
//! The server has no query language of its own and no read-only session,
//! so the connection is a `ClientGuard`: a console request that is not a
//! read is refused before it is sent.

#![expect(dead_code, reason = "first pass; connection getters are wired as more calls land")]

mod api;
mod capabilities;
mod catalog;
mod connection;
mod dialect;
mod driver;
mod editor_session;
mod endpoint;
mod errors;
mod field_types;
mod write_batch;

pub use dialect::TypesenseDialect;
pub use driver::TypesenseDriver;
