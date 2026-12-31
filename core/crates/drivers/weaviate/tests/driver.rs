//! Weaviate driver tests that need no server.
//!
//! The document conformance suite (`document_conformance_suite!`) and the
//! TLS suite are wired once a `WeaviateFixture` exists in
//! `tablepro-test-fixtures`, which is a shared crate this lane does not
//! touch. The lead adds the fixture and a `conformance_engine` module,
//! laid out as the MongoDB driver's, when the engine lands. Until then
//! the table-tab grid is served by the core Weaviate query path, which is
//! also a shared-core change; see `core/docs/drivers/weaviate.md`.

use tablepro_core::{AuthMode, DataModel, DatabaseDriver, ReadOnlyEnforcement, StatementStop};
use tablepro_driver_weaviate::WeaviateDriver;

#[test]
fn the_driver_names_itself_weaviate() {
    let driver = WeaviateDriver;
    assert_eq!(driver.id(), "weaviate");
    assert_eq!(driver.display_name(), "Weaviate");
}

#[test]
fn the_capabilities_describe_a_document_engine_over_http() {
    let capabilities = WeaviateDriver.capabilities();
    assert_eq!(capabilities.data_model, DataModel::Document);
    assert_eq!(capabilities.default_port(), Some(443));
    assert!(capabilities.supports(AuthMode::Password));
    assert!(!capabilities.username_required);
    assert_eq!(capabilities.read_only, ReadOnlyEnforcement::ClientGuard);
    assert_eq!(capabilities.statement_stop, StatementStop::Abandon);
    assert!(!capabilities.database_required);
}
