//! The Cloudflare D1 driver: SQL over the Cloudflare REST API.
//!
//! D1 is SQLite behind an HTTP API. Each call is one `POST` of a single
//! statement to `/accounts/<account>/d1/database/<database>/raw`, with no
//! session the server keeps between two of them: there is no baton, no
//! cursor, no interactive transaction. The whole answer comes back at
//! once as JSON.
//!
//! The server runs SQLite, so the dialect, the structure plans, the dump
//! and the catalog reads are SQLite's, shared through
//! `tablepro-sqlite-dialect`. What is the driver's own is the wire: the
//! REST envelope, the JSON encoding of values, and the fact that a save
//! lands one statement at a time with nothing that takes it back.

mod capabilities;
mod catalog;
mod client;
mod connection;
mod driver;
mod editor_run;
mod editor_session;
mod endpoint;
mod errors;
mod read;
mod read_only;
mod value;
mod wire;
mod write_batch;

pub use driver::CloudflareD1Driver;
