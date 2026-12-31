//! The Trino driver: Trino's HTTP client protocol spoken directly over
//! the target's transport.
//!
//! Trino runs a query in steps. A POST of the SQL to `/v1/statement`
//! answers with a batch of rows and a `nextUri`; each GET of that URI
//! brings the next batch, until an answer carries none. A DELETE of the
//! URI stops the query on the coordinator, which is the statement stop.
//!
//! prusto, the only Trino client on crates.io, reaches the server with
//! reqwest, which dials a URL itself and brings its own TLS, so it cannot
//! run over the transport or the workspace's trust. The wire is small, so
//! it is spoken here over `tablepro-net` instead (adding-drivers.md
//! section 1).

mod cancel;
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
mod protocol;
mod result_stream;
mod value_decode;
mod write_batch;

pub use dialect::TrinoDialect;
pub use driver::TrinoDriver;
