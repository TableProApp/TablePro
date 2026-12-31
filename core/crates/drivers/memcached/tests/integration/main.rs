//! Memcached against a real server. Every test starts its own container and
//! is ignored without Docker.

#![expect(
    clippy::expect_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

mod memcached_live;
mod support;
