//! etcd against a real server. Every test that needs one is ignored
//! unless `TABLEPRO_ETCD_ADDR` names a reachable etcd gateway (default
//! `127.0.0.1:2379`), started with `docker run -p 2379:2379 ... etcd`.
//!
//! The keyspace, large-table, values and TLS conformance suites still
//! need an `EtcdFixture` in `tablepro-test-fixtures`, which is a shared
//! change the lead makes when the crate joins the workspace.

#![expect(
    clippy::expect_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

mod commands;
mod support;
