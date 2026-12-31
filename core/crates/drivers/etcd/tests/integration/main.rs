//! etcd against a real server. Every test that needs one starts its own
//! etcd container and is ignored without Docker.

#![expect(
    clippy::expect_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

mod commands;
mod support;
