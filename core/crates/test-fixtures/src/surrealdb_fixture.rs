use std::time::Duration;

use testcontainers::core::IntoContainerPort;
use testcontainers::{ContainerAsync, GenericImage, ImageExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::container_report::{container_state, log_tail};
use crate::container_start::start_container;
use crate::{ExecOutput, FixtureCredentials, FixtureError, ServerVersion, SurrealVersion};

const PORT: u16 = SurrealdbFixture::PORT;
const USER: &str = "root";
const SERVICE: &str = "surrealdb";
const READY_TIMEOUT: Duration = Duration::from_secs(60);
// A connection that is accepted and never answered must not use up the deadline.
const READY_ATTEMPT: Duration = Duration::from_secs(5);
const READY_RETRY: Duration = Duration::from_millis(250);

/// A SurrealDB server with the in-memory store and a root login, reached
/// over the HTTP RPC the driver speaks. No TLS, no namespace or database:
/// the tests define those through the driver.
pub struct SurrealdbFixture {
    container: ContainerAsync<GenericImage>,
    password: String,
    host: String,
    port: u16,
    version: SurrealVersion,
}

impl SurrealdbFixture {
    pub const PORT: u16 = 8000;

    pub async fn start() -> Result<Self, FixtureError> {
        let password = FixtureCredentials::generate_password();
        let version = SurrealVersion::selected()?;
        let container = start_container(|| {
            version
                .image()
                .generic()
                .with_exposed_port(PORT.tcp())
                .with_cmd(start_command(&password))
        })
        .await?;
        let host = container.get_host().await?.to_string();
        let port = container.get_host_port_ipv4(PORT).await?;
        let fixture = Self {
            container,
            password,
            host,
            port,
            version,
        };
        fixture.wait_ready(READY_TIMEOUT).await?;
        Ok(fixture)
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn version(&self) -> SurrealVersion {
        self.version
    }

    /// The root user, which the driver signs in as with HTTP Basic.
    pub fn credentials(&self) -> FixtureCredentials {
        FixtureCredentials::new(USER, &self.password)
    }

    pub fn container(&self) -> &ContainerAsync<GenericImage> {
        &self.container
    }

    pub async fn exec(&self, command: &[&str]) -> Result<ExecOutput, FixtureError> {
        ExecOutput::run(&self.container, command).await
    }

    /// Poll `/health`, which answers 200 once the server takes queries.
    async fn wait_ready(&self, timeout: Duration) -> Result<(), FixtureError> {
        let deadline = Instant::now() + timeout;
        let request = health_request(&self.host);
        loop {
            let attempt = exchange(&self.host, self.port, &request);
            let last_reply = match tokio::time::timeout(READY_ATTEMPT, attempt).await {
                Ok(Ok(reply)) if status_code(&reply) == Some(200) => return Ok(()),
                Ok(Ok(reply)) => reply_summary(&reply),
                Ok(Err(error)) => error.to_string(),
                Err(_) => format!("no reply within {} seconds", READY_ATTEMPT.as_secs()),
            };
            if !self.container.is_running().await? {
                return Err(not_ready(&self.container, "the container exited".to_owned(), last_reply).await);
            }
            if Instant::now() >= deadline {
                let reason = format!("no answer within {} seconds", timeout.as_secs());
                return Err(not_ready(&self.container, reason, last_reply).await);
            }
            tokio::time::sleep(READY_RETRY).await;
        }
    }
}

/// `surreal start` with an in-memory store, bound to every interface so
/// the published port reaches it, and the root login the tests use.
fn start_command(password: &str) -> Vec<String> {
    vec![
        "start".to_owned(),
        "--user".to_owned(),
        USER.to_owned(),
        "--pass".to_owned(),
        password.to_owned(),
        "--bind".to_owned(),
        format!("0.0.0.0:{PORT}"),
        "memory".to_owned(),
    ]
}

fn health_request(host: &str) -> String {
    format!("GET /health HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\r\n")
}

async fn exchange(host: &str, port: u16, request: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect((host, port)).await?;
    stream.write_all(request.as_bytes()).await?;
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).await?;
    Ok(String::from_utf8_lossy(&reply).into_owned())
}

fn status_code(reply: &str) -> Option<u16> {
    let status_line = reply.lines().next()?;
    let mut parts = status_line.split_whitespace();
    parts.next().filter(|version| version.starts_with("HTTP/"))?;
    parts.next()?.parse().ok()
}

fn reply_summary(reply: &str) -> String {
    let status = reply.lines().next().unwrap_or_default();
    match status.is_empty() {
        true => "an empty reply".to_owned(),
        false => status.to_owned(),
    }
}

async fn not_ready(container: &ContainerAsync<GenericImage>, reason: String, last_reply: String) -> FixtureError {
    FixtureError::ContainerNotReady {
        service: SERVICE,
        reason,
        last_reply,
        state: container_state(container).await,
        logs: log_tail(container).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_command_runs_an_in_memory_server_bound_to_all_interfaces() {
        let command = start_command("secret");

        assert_eq!(command.first().map(String::as_str), Some("start"));
        assert_eq!(command.last().map(String::as_str), Some("memory"));
        let joined = command.join(" ");
        assert!(joined.contains("--user root"), "{joined}");
        assert!(joined.contains("--pass secret"), "{joined}");
        assert!(joined.contains("--bind 0.0.0.0:8000"), "{joined}");
    }

    #[test]
    fn the_health_request_targets_the_health_path() {
        let request = health_request("localhost");

        assert!(
            request.starts_with("GET /health HTTP/1.0\r\nHost: localhost\r\n"),
            "{request}"
        );
        assert!(request.ends_with("\r\n\r\n"), "{request}");
    }

    #[test]
    fn only_an_http_status_line_yields_a_status() {
        assert_eq!(status_code("HTTP/1.0 200 OK\r\n\r\n"), Some(200));
        assert_eq!(status_code("HTTP/1.1 503 Service Unavailable\r\n\r\n"), Some(503));
        assert_eq!(status_code("not http\r\n"), None);
        assert_eq!(status_code(""), None);
    }
}
