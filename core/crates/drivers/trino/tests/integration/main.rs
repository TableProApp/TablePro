//! Trino against a real coordinator. Every test that needs one starts its
//! own container and is ignored without Docker.

#![expect(
    clippy::expect_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

mod support;
mod trino_live;
