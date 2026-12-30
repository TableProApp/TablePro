//! Elasticsearch against real clusters. A test that needs one starts its
//! own container and is ignored without Docker.
//!
//! The document conformance suite, the TLS suite and an
//! `ElasticsearchFixture` in `tablepro-test-fixtures` wire in once the
//! Query DSL layer lands in `tablepro-core`, as the MongoDB target wires
//! `document_conformance_suite!` against `MongoFixture`. See
//! `core/docs/drivers/elasticsearch.md`.

#![expect(
    clippy::expect_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

use tablepro_core::DatabaseDriver;
use tablepro_driver_elasticsearch::ElasticsearchDriver;

#[test]
fn the_driver_reports_its_identity_and_defaults() {
    let driver = ElasticsearchDriver;

    assert_eq!(driver.id(), "elasticsearch");
    assert_eq!(driver.display_name(), "Elasticsearch");
    assert_eq!(driver.capabilities().default_port(), Some(9200));
}

#[ignore = "requires docker"]
#[test]
fn smoke_catalog_over_a_container() {
    // Placeholder for the catalogue read against a started container:
    // connect, list indices, read one index's columns and count. Filled in
    // with the ElasticsearchFixture the lead adds to tablepro-test-fixtures.
}
