//! What the Kafka integration modules share: a fixture broker, a target
//! over its mapped port, and one-line calls.

use std::sync::Arc;
use std::time::Duration;

use secrecy::SecretString;
use tablepro_core::{
    CallOptions, ConnectEnvironment, ConnectOptions, ConnectTarget, Connection, Credentials, DatabaseDriver,
    LivenessPolicy, NetworkEndpoint, NetworkTarget, TlsConfig, Transport, WorkspaceSettings,
};
use tablepro_driver_kafka::KafkaDriver;
use tablepro_net::DirectTcpTransport;
use tablepro_test_fixtures::KafkaFixture;
use tablepro_test_support::conformance::test_liveness;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub const CALL: Duration = Duration::from_secs(30);

pub fn within(limit: Duration) -> CallOptions {
    CallOptions::new(Some(Instant::now() + limit), CancellationToken::new())
}

/// A topic name no other test uses, so tests sharing a broker never meet.
pub fn unique(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    format!("tp_{prefix}_{nanos:x}")
}

pub fn direct(host: &str, port: u16, liveness: &LivenessPolicy) -> Arc<dyn Transport> {
    let endpoint = NetworkEndpoint::new(host, port).expect("a valid endpoint");
    Arc::new(DirectTcpTransport::new(endpoint, liveness))
}

/// No login, which the driver reads as a plain listener (PLAINTEXT).
pub fn anonymous() -> Credentials {
    Credentials::Password {
        username: String::new(),
        password: SecretString::from(String::new()),
    }
}

pub fn fixture_options(fixture: &KafkaFixture) -> ConnectOptions {
    let liveness = test_liveness();
    ConnectOptions {
        target: ConnectTarget::Network(NetworkTarget {
            transport: direct(fixture.host(), fixture.port(), &liveness),
            credentials: anonymous(),
            database: None,
            tls: TlsConfig::disabled(),
            options: Default::default(),
        }),
        workspace_settings: WorkspaceSettings::workspace(false),
        liveness,
        environment: ConnectEnvironment::new("test"),
    }
}

pub async fn start() -> KafkaFixture {
    KafkaFixture::start().await.expect("a Kafka container")
}

pub async fn connect(fixture: &KafkaFixture) -> Arc<dyn Connection> {
    KafkaDriver
        .connect(fixture_options(fixture), CancellationToken::new())
        .await
        .expect("a connection")
}
