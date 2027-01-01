use std::time::Duration;

use testcontainers::core::IntoContainerPort;
use testcontainers::{ContainerAsync, GenericImage, ImageExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::container_report::{container_state, log_tail};
use crate::container_start::start_container;
use crate::{EtcdVersion, ExecOutput, FixtureError, ServerVersion};

const PORT: u16 = EtcdFixture::PORT;
const SERVICE: &str = "etcd";
const READY_TIMEOUT: Duration = Duration::from_secs(60);
// A connect that hangs must not use up the deadline.
const READY_ATTEMPT: Duration = Duration::from_secs(5);
const READY_RETRY: Duration = Duration::from_millis(250);
const READY_MARKER: &[u8] = b"ready to serve client requests";

/// A single-node etcd with authentication off, reached over its v3
/// gRPC-gateway JSON API on `PORT`.
pub struct EtcdFixture {
    container: ContainerAsync<GenericImage>,
    host: String,
    port: u16,
    version: EtcdVersion,
}

impl EtcdFixture {
    pub const PORT: u16 = 2379;

    pub async fn start() -> Result<Self, FixtureError> {
        let version = EtcdVersion::selected()?;
        let container = start_container(|| {
            version
                .image()
                .generic()
                .with_exposed_port(PORT.tcp())
                // The image's default command binds the client API to localhost,
                // which the mapped port cannot reach, so listen on every interface.
                // The embedded gRPC-gateway dials the advertised URL to reach its
                // own backend, and 0.0.0.0 is not dialable, so advertise loopback.
                // etcd runs with authentication off by default.
                .with_cmd([
                    "etcd",
                    "--listen-client-urls",
                    "http://0.0.0.0:2379",
                    "--advertise-client-urls",
                    "http://127.0.0.1:2379",
                ])
        })
        .await?;
        let host = container.get_host().await?.to_string();
        let port = container.get_host_port_ipv4(PORT).await?;
        let fixture = Self {
            container,
            host,
            port,
            version,
        };
        fixture.wait_ready().await?;
        Ok(fixture)
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn version(&self) -> EtcdVersion {
        self.version
    }

    pub fn container(&self) -> &ContainerAsync<GenericImage> {
        &self.container
    }

    pub async fn exec(&self, command: &[&str]) -> Result<ExecOutput, FixtureError> {
        ExecOutput::run(&self.container, command).await
    }

    /// etcd is up once it logs that it serves client requests; a TCP
    /// connect to the gateway stands in before that line arrives.
    async fn wait_ready(&self) -> Result<(), FixtureError> {
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            if self.serving().await {
                return Ok(());
            }
            if !self.container.is_running().await? {
                return Err(self.not_ready("the container exited").await);
            }
            if Instant::now() >= deadline {
                return Err(self.not_ready("etcd did not serve client requests").await);
            }
            tokio::time::sleep(READY_RETRY).await;
        }
    }

    async fn serving(&self) -> bool {
        if self.ready_logged().await {
            return true;
        }
        let connect = TcpStream::connect((self.host.as_str(), self.port));
        matches!(tokio::time::timeout(READY_ATTEMPT, connect).await, Ok(Ok(_)))
    }

    async fn ready_logged(&self) -> bool {
        let stdout = self.container.stdout_to_vec().await.unwrap_or_default();
        let stderr = self.container.stderr_to_vec().await.unwrap_or_default();
        is_ready(&stdout) || is_ready(&stderr)
    }

    async fn not_ready(&self, reason: &str) -> FixtureError {
        FixtureError::ContainerNotReady {
            service: SERVICE,
            reason: reason.to_owned(),
            last_reply: String::new(),
            state: container_state(&self.container).await,
            logs: log_tail(&self.container).await,
        }
    }
}

/// Whether a log stream says etcd is serving client requests.
fn is_ready(output: &[u8]) -> bool {
    output.windows(READY_MARKER.len()).any(|window| window == READY_MARKER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ready_marker_is_found_in_the_log() {
        let log = br#"{"level":"info","msg":"ready to serve client requests"}"#;
        assert!(is_ready(log));
        assert!(!is_ready(b"etcd Starting an etcd server"));
    }
}
