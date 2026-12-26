//! libSQL against a real server. Every test that needs one starts its own
//! container and is ignored without Docker.

#![expect(
    clippy::expect_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

mod conformance_engine;
mod dump;
mod metadata;
mod round_trip;
mod sessions;
mod support;
mod tls;
mod value_corpus;
mod writes;
