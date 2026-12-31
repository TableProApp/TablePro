//! The Neo4j driver's integration target.
//!
//! A test that needs a server starts its own container and is marked
//! `#[ignore = "requires docker"]`, the way the PostgreSQL and MongoDB
//! targets are.
//!
//! Which conformance suites apply waits on the core's graph model. The SQL
//! suites do not fit Cypher, and `keyspace_conformance_suite!` /
//! `document_conformance_suite!` describe other shapes. A graph conformance
//! suite is a core prerequisite; see `core/docs/drivers/neo4j.md`. The TLS
//! suite applies once the relay carries the handshake (`support::tls`).

mod statements;
mod support;
