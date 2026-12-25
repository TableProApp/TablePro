use std::time::Duration;

use testcontainers::core::IntoContainerPort;
use testcontainers::{ContainerAsync, ContainerRequest, GenericImage, ImageExt};
use tokio::time::Instant;

use crate::container_start::start_container;
use crate::{CockroachVersion, ExecOutput, FixtureCredentials, FixtureError, ServerVersion};

const PORT: u16 = 26257;
const DATABASE: &str = "defaultdb";
const USER: &str = "root";
const SERVICE: &str = "cockroach";
const READY_TIMEOUT: Duration = Duration::from_secs(60);
const READY_RETRY: Duration = Duration::from_millis(250);

/// A CockroachDB node of its own that keeps its data in memory. It runs
/// insecure, so it takes `root` without a password and speaks no TLS:
/// the login and TLS are the PostgreSQL driver's own, which the
/// PostgreSQL fixture covers.
pub struct CockroachFixture {
    container: ContainerAsync<GenericImage>,
    version: CockroachVersion,
    host: String,
    port: u16,
}

impl CockroachFixture {
    pub async fn start() -> Result<Self, FixtureError> {
        let version = CockroachVersion::selected()?;
        // The image's own start script makes a database once the node is up
        // and stops the container when the node made it first.
        let container = start_container(|| -> ContainerRequest<GenericImage> {
            version
                .image()
                .generic()
                .with_exposed_port(PORT.tcp())
                .with_entrypoint("/cockroach/cockroach")
                .with_cmd([
                    "start-single-node",
                    "--insecure",
                    "--store=type=mem,size=640MiB",
                    "--cache=64MiB",
                    "--max-sql-memory=128MiB",
                ])
        })
        .await?;
        let host = container.get_host().await?.to_string();
        let port = container.get_host_port_ipv4(PORT).await?;
        let fixture = Self {
            container,
            version,
            host,
            port,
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

    pub fn database(&self) -> &str {
        DATABASE
    }

    pub fn version(&self) -> CockroachVersion {
        self.version
    }

    pub fn password_credentials(&self) -> FixtureCredentials {
        FixtureCredentials::new(USER, "")
    }

    /// Run SQL through the server's own shell, inside the container.
    pub async fn sql(&self, sql: &str) -> Result<ExecOutput, FixtureError> {
        ExecOutput::run(&self.container, &["cockroach", "sql", "--insecure", "-e", sql]).await
    }

    async fn wait_ready(&self) -> Result<(), FixtureError> {
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            if !self.container.is_running().await? {
                return Err(self.not_ready("the container exited").await);
            }
            if self.sql("SELECT 1").await?.succeeded() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(self.not_ready("the server took no statement").await);
            }
            tokio::time::sleep(READY_RETRY).await;
        }
    }

    async fn not_ready(&self, reason: &str) -> FixtureError {
        let stderr = self.container.stderr_to_vec().await.unwrap_or_default();
        FixtureError::ContainerNotReady {
            service: SERVICE,
            reason: reason.to_owned(),
            last_reply: String::new(),
            state: String::new(),
            logs: String::from_utf8_lossy(&stderr).into_owned(),
        }
    }
}
