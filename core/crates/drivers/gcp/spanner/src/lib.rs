//! The Spanner driver, a first-pass scaffold.
//!
//! Capabilities and credentials (through `tablepro-gcp-auth`) are in
//! place so the connect dialog and the registry carry the engine. The SQL
//! path, over Spanner's gRPC API, is not implemented: the client
//! libraries on crates.io bundle their own transport and TLS, so fitting
//! them to the driver contract, or writing the wire over `tablepro-net`,
//! is the next step. GoogleSQL would share BigQuery's dialect once a
//! `SqlGrammar::GoogleSql` variant lands in core.

mod capabilities;
mod driver;

pub use driver::SpannerDriver;
