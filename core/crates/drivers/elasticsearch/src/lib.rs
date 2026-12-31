//! The Elasticsearch driver: the REST API over HTTP, with rustls on
//! aws-lc-rs, reached through whatever transport the target carries.
//!
//! Elasticsearch is a document and search engine. An index is a table and
//! its documents are rows: an index opens in a table tab, its mapping
//! fields as columns, read through `_search` and written through `_bulk`.
//! The editor takes Kibana Dev Tools console input, one `METHOD /path`
//! request with an optional JSON body. There is one logical database, so
//! indices sit directly under the cluster.
//!
//! The HTTP, TLS and transport layers mirror the libSQL driver: the
//! service URL names the server the transport reaches, never the socket it
//! opens, so the certificate is checked against `tls_server_name()` and an
//! SSH forward reaches no other host.
//!
//! A document and search engine has no SQL and no mongosh shell, so the
//! read, filter and write of an index in the table tab go through a query
//! layer of their own rather than through `tablepro_core::document`, which
//! builds mongosh. That layer, the `SqlGrammar::Elasticsearch` grammar it
//! dispatches on and the `ServerCode::Elasticsearch` the errors carry are
//! additions to `tablepro-core`; see `core/docs/drivers/elasticsearch.md`.

#![expect(
    dead_code,
    reason = "first pass; error and wire fields are wired as the query layer lands"
)]

mod auth;
mod capabilities;
mod catalog;
mod client;
mod connection;
mod console;
mod dialect;
mod driver;
mod editor_session;
mod endpoint;
mod errors;
mod server_version;
mod wire;

pub use dialect::ElasticsearchDialect;
pub use driver::ElasticsearchDriver;
