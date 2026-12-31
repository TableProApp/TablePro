//! The Qdrant driver: the vector search engine over its REST API, with
//! rustls on aws-lc-rs.
//!
//! Qdrant holds collections of points. A point has an id, one or more
//! named vectors and a payload of fields, so a collection is a document
//! table: it opens in a table tab, with `id` the key column, the payload
//! fields next and the vectors last. The driver speaks the REST API over
//! hyper on the target's transport, the way the Apple plugin speaks it
//! over URLSession, rather than the official gRPC client (see
//! `docs/drivers/qdrant.md`, Client library).
//!
//! The reads and saves are the engine's own REST calls, every value
//! bound into a JSON request and never written into the path. The editor
//! takes the same `METHOD /path` console the Apple plugin takes.
//!
//! First implementation pass: the editor's grammar and the history's
//! credential check need the shared `SqlGrammar::Qdrant` variant and the
//! `sql_syntax::qdrant` module, which land on the group branch. The data
//! path, catalogue, reads and saves below do not depend on them.

mod capabilities;
mod catalog;
mod connection;
mod console;
mod dialect;
mod driver;
mod editor_run;
mod editor_session;
mod endpoint;
mod errors;
mod point;
mod reads;
mod rest;
mod write;

pub use dialect::QdrantDialect;
pub use driver::QdrantDriver;
