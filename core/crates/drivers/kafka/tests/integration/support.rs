//! What the Kafka integration modules share: a target over the broker the
//! environment names, and a sidebar scan helper.

use std::sync::Arc;
use std::time::Duration;

use secrecy::SecretString;
use tablepro_core::{
    CallOptions, ConnectEnvironment, ConnectOptions, ConnectTarget, Credentials, LivenessPolicy, NetworkEndpoint,
    NetworkTarget, TlsConfig, Transport, WorkspaceSettings,
};
use tablepro_net::DirectTcpTransport;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub const CALL: Duration = Duration::from_secs(30);

/// The broker a test connects to, or `None` when the environment names
/// none, so the test is skipped.
pub fn bootstrap() -> Option<(String, u16)> {
    let value = std::env::var("TABLEPRO_KAFKA_BOOTSTRAP").ok()?;
    let (host, port) = value.rsplit_once(':')?;
    Some((host.to_owned(), port.parse().ok()?))
}

pub fn within(limit: Duration) -> CallOptions {
    CallOptions::new(Some(Instant::now() + limit), CancellationToken::new())
}

pub fn direct(host: &str, port: u16, liveness: &LivenessPolicy) -> Arc<dyn Transport> {
    let endpoint = NetworkEndpoint::new(host, port).expect("a valid endpoint");
    Arc::new(DirectTcpTransport::new(endpoint, liveness))
}

pub fn anonymous() -> Credentials {
    Credentials::Password {
        username: String::new(),
        password: SecretString::from(String::new()),
    }
}

pub fn options(host: &str, port: u16) -> ConnectOptions {
    let liveness = LivenessPolicy::DESKTOP;
    ConnectOptions {
        target: ConnectTarget::Network(NetworkTarget {
            transport: direct(host, port, &liveness),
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
