//! An encrypted team library against a running tablepro-cloud: core/docs/testing.md, tablepro-cloud stack.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "a test runs the cloud stack's node scripts, and record fields compare as JSON values"
)]
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

#[path = "../../../account/tests/way_in/mod.rs"]
#[expect(dead_code, reason = "the shared way in carries steps only the account's tests use")]
mod way_in;

mod computer;
mod conversion;
mod faults;
mod in_hand;
mod library;
mod off_meanwhile;
mod old_app;
mod out_of_the_team;
mod people;
mod recovered;
mod rehearsal;
mod restored;
mod restored_approvals;
mod stack;
mod story;
mod team;
mod wire;
