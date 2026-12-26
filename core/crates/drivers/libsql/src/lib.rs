//! The libSQL driver: the Hrana protocol over HTTP, as a libSQL server
//! and Turso speak it, with every connection dialled through the
//! target's transport.
//!
//! The server runs SQLite, so the dialect, the structure plans and the
//! catalog reads are SQLite's, shared through `tablepro-sqlite-dialect`.
//! A statement runs on a stream, which the server keeps between two
//! requests under a token it calls a baton: reads open one and close it
//! again, and an editor transaction lives on one. The server stops a
//! statement whose request was dropped, and rolls back its transaction.

mod capabilities;
mod catalog;
mod check;
mod client;
mod connection;
mod cursor_reader;
mod driver;
mod editor_run;
mod editor_session;
mod encode;
mod endpoint;
mod errors;
mod hrana;
mod result_stream;
mod stream;
mod wire_value;
mod write_batch;

pub use driver::LibsqlDriver;
