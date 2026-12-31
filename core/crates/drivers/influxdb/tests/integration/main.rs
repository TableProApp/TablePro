//! InfluxDB against real servers. The offline check needs no server; the
//! live tests in `influxdb_live` start their own container and are
//! `#[ignore = "requires docker"]`.

#![expect(
    clippy::expect_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

mod influxdb_live;
mod support;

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
