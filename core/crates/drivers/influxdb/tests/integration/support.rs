//! What the InfluxDB integration modules share: a target over the fixture's
//! port, one-line calls, and a connection built through the real driver.

use std::sync::Arc;
use std::time::Duration;

use secrecy::SecretString;
use tablepro_core::statement::{Statement, StatementBuilder};
use tablepro_core::{
    CallOptions, ConnectEnvironment, ConnectOptions, ConnectTarget, Connection, Credentials, DatabaseDriver,
    LivenessPolicy, NetworkEndpoint, NetworkTarget, TlsConfig, Transport, WorkspaceSettings,
};
use tablepro_driver_influxdb::InfluxDriver;
use tablepro_net::DirectTcpTransport;
use tablepro_test_fixtures::{FixtureCredentials, InfluxFixture};
use tablepro_test_support::conformance::test_liveness;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub const CALL: Duration = Duration::from_secs(30);

pub fn within(limit: Duration) -> CallOptions {
    CallOptions::new(Some(Instant::now() + limit), CancellationToken::new())
}

pub fn statement(sql: &str) -> Statement {
    let mut builder = StatementBuilder::new();
    builder.push_sql(sql);
    builder.finish()
}

pub fn direct(host: &str, port: u16, liveness: &LivenessPolicy) -> Arc<dyn Transport> {
    let endpoint = NetworkEndpoint::new(host, port).expect("a valid endpoint");
    Arc::new(DirectTcpTransport::new(endpoint, liveness))
}

pub fn token(credentials: &FixtureCredentials) -> Credentials {
    Credentials::Password {
        username: credentials.username.clone(),
        password: SecretString::from(credentials.password.clone()),
    }
}

pub fn fixture_options(fixture: &InfluxFixture) -> ConnectOptions {
    let liveness = test_liveness();
    ConnectOptions {
        target: ConnectTarget::Network(NetworkTarget {
            transport: direct(fixture.host(), fixture.port(), &liveness),
            credentials: token(&fixture.credentials()),
            database: Some(InfluxFixture::DATABASE.to_owned()),
            tls: TlsConfig::disabled(),
            options: Default::default(),
        }),
        workspace_settings: WorkspaceSettings::workspace(false),
        liveness,
        environment: ConnectEnvironment::new("test"),
    }
}

pub async fn start() -> InfluxFixture {
    InfluxFixture::start().await.expect("an InfluxDB container")
}

pub async fn connect(fixture: &InfluxFixture) -> Arc<dyn Connection> {
    InfluxDriver
        .connect(fixture_options(fixture), CancellationToken::new())
        .await
        .expect("a connection")
}
