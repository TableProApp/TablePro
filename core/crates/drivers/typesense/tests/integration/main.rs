//! Integration tests for the Typesense driver.
//!
//! The suites that need a server start their own container and are marked
//! `#[ignore = "requires docker"]`, as in the PostgreSQL driver.
//!
//! GAP (follow-up): the document conformance suite
//! (`document_conformance_suite!`), the TLS suite and a
//! `TypesenseFixture` in `tablepro-test-fixtures` are wired once the
//! crate builds against the core document path. See
//! `core/docs/drivers/typesense.md`. The driver's own unit tests
//! (capabilities, errors, catalog, field mapping, dialect, the console
//! request parser) live beside the code.

#[test]
#[ignore = "requires docker and a TypesenseFixture; see the module docs"]
fn placeholder() {}
