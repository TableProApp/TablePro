//! Trino against a real coordinator. The conformance suites and a
//! `TrinoFixture` that starts a container are added with the shared
//! test-fixtures crate, which this first pass leaves to the lead.

#![expect(
    clippy::expect_used,
    reason = "a setup helper fails a test the way the test functions themselves do"
)]

use tablepro_core::DatabaseDriver;
use tablepro_driver_trino::TrinoDriver;

#[test]
fn the_driver_names_itself_and_its_port() {
    let driver = TrinoDriver;

    assert_eq!(driver.id(), "trino");
    assert_eq!(driver.display_name(), "Trino");
    assert_eq!(driver.capabilities().default_port(), Some(8080));
}
