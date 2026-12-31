//! The Neo4j driver: neo4rs over Bolt, reached through the target's
//! transport.
//!
//! Neo4j is a property graph read and written in Cypher. It fits none of
//! the three data models the core has today (`Relational`, `KeyValue`,
//! `Document`), so this crate cannot be registered until the core gains a
//! graph model and a Cypher grammar. What each prerequisite is, and why
//! the engine needs it, is in `core/docs/drivers/neo4j.md`. Until then the
//! crate stands as the design the lead lands those core changes against:
//!
//! - `DataModel::Graph` and `EngineCategory::Graph`, so the sidebar lists
//!   node labels and relationship types and a label opens in a table tab.
//!   `capabilities.rs` names `Document` as the nearest existing surface so
//!   that one file builds against the core as it is now.
//! - `SqlGrammar::Cypher` with a `sql_syntax::cypher` module: the splitter,
//!   the read/write classifier and the credential scanner the editor and
//!   the history need. `dialect.rs` returns this variant.
//! - `ServerCode::Neo4j { status }`, so a Neo4j status code such as
//!   `Neo.ClientError.Security.Unauthorized` survives into the error.
//!
//! neo4rs dials the server itself and runs its own TLS, so an SSH forward
//! reaches it through a local relay rather than a stream handed in. The
//! design is in `endpoint.rs`.

#![expect(
    dead_code,
    reason = "design scaffolding; wired once the core gains a graph model, see the crate doc"
)]

mod capabilities;
mod connection;
mod dialect;
mod driver;
mod editor_run;
mod editor_session;
mod endpoint;
mod errors;
mod server_version;

pub use dialect::CypherDialect;
pub use driver::Neo4jDriver;
