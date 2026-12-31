//! The BigQuery driver: GoogleSQL over the REST v2 API, with
//! Application Default Credentials or a service-account key from
//! `tablepro-gcp-auth`.
//!
//! BigQuery is a cloud analytics warehouse reached over HTTPS at a fixed
//! Google host, so the driver dials Google directly rather than through
//! the connection's transport, and the credential is a token rather than
//! a password. The sidebar lists datasets as schemas and their tables and
//! views; a read runs through jobs.query. First pass: reads and the
//! catalog work; writes, structure changes, result pagination and
//! query-plan support are gaps.

mod capabilities;
mod connection;
mod decode;
mod dialect;
mod driver;
mod editor_session;
mod errors;
mod rest;

pub use dialect::BigQueryDialect;
pub use driver::BigQueryDriver;
