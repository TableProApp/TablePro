//! Shared helpers for the Neo4j integration tests.
//!
//! The container is `neo4j:5` with `NEO4J_AUTH=neo4j/<password>`, Bolt on
//! 7687. The suite waits for the HTTP endpoint on 7474 before it connects,
//! since Bolt answers a moment later. The CI matrix also runs it on the
//! 4.4 LTS line.
//!
//! Filled in with the live driver once the crate builds. Kept so the
//! layout matches the PostgreSQL and MongoDB targets.

#![allow(dead_code, reason = "the live server tests that use these are not written yet")]

pub(crate) const IMAGE: &str = "neo4j:5";
pub(crate) const BOLT_PORT: u16 = 7687;
pub(crate) const HTTP_PORT: u16 = 7474;
