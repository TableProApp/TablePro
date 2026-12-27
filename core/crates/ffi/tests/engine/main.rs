#![cfg(feature = "oracle")]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

mod catalog;
mod connect;
#[cfg(feature = "debugger")]
mod debugger;
mod details;
mod principals;
mod run;
mod sql;
mod stream;
mod support;
