//! The driver's static surface, with no server.
//!
//! The document and TLS conformance suites (`document_conformance_suite!`,
//! `tls_conformance_suite!`) and a `SurrealFixture` in
//! `tablepro-test-fixtures` are the follow-up that proves the driver
//! against a real server; both live in shared crates the group branch
//! wires in.

use tablepro_core::{DataModel, DatabaseDriver, ReadOnlyEnforcement, StatementStop};
use tablepro_driver_surrealdb::SurrealDriver;

#[test]
fn the_driver_names_itself_and_its_model() {
    let driver = SurrealDriver;
    assert_eq!(driver.id(), "surrealdb");
    assert_eq!(driver.display_name(), "SurrealDB");

    let capabilities = driver.capabilities();
    assert_eq!(capabilities.data_model, DataModel::Document);
    assert_eq!(capabilities.default_port(), Some(8000));
    assert_eq!(capabilities.read_only, ReadOnlyEnforcement::ClientGuard);
    assert_eq!(capabilities.statement_stop, StatementStop::Abandon);
}
