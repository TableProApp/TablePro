//! InfluxDB integration target.
//!
//! The offline checks here run without a server. The conformance suites
//! (`connection_conformance_suite!`, the TLS suite) need an `InfluxFixture`
//! in `tablepro-test-fixtures`, a shared crate this lane does not touch;
//! the lead adds the fixture and wires the suites when the crate joins the
//! workspace. Those tests start their own container and are
//! `#[ignore = "requires docker"]`.

use tablepro_core::{AuthMode, DataModel, DatabaseDriver, EngineCategory, ReadOnlyEnforcement};
use tablepro_driver_influxdb::InfluxDriver;

#[test]
fn the_driver_reports_a_timeseries_store_reached_over_http() {
    let driver = InfluxDriver;
    assert_eq!(driver.id(), "influxdb");
    assert_eq!(driver.display_name(), "InfluxDB");
    assert_eq!(driver.category(), EngineCategory::Analytical);

    let capabilities = driver.capabilities();
    assert_eq!(capabilities.data_model, DataModel::Relational);
    assert_eq!(capabilities.default_port(), Some(8086));
    assert!(capabilities.supports(AuthMode::Password));
    // No read-only session, and no grid save, so every request is a read.
    assert_eq!(capabilities.read_only, ReadOnlyEnforcement::ClientGuard);
}
