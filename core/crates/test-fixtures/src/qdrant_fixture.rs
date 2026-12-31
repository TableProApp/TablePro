use std::time::Duration;

use testcontainers::core::IntoContainerPort;
use testcontainers::{ContainerAsync, GenericImage};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::container_report::{container_state, log_tail};
use crate::container_start::start_container;
use crate::{ExecOutput, FixtureCredentials, FixtureError, QdrantVersion, ServerVersion};

const REST_PORT: u16 = QdrantFixture::REST_PORT;
const SERVICE: &str = "qdrant";
const READY_TIMEOUT: Duration = Duration::from_secs(60);
// A connection that is accepted and never answered must not use up the deadline.
const READY_ATTEMPT: Duration = Duration::from_secs(5);
const READY_RETRY: Duration = Duration::from_millis(250);

/// A Qdrant server over its REST port, no API key, as a server started
/// without one takes requests with no `api-key` header.
pub struct QdrantFixture {
    container: ContainerAsync<GenericImage>,
    host: String,
    port: u16,
    version: QdrantVersion,
}

impl QdrantFixture {
    pub const REST_PORT: u16 = 6333;

    pub async fn start() -> Result<Self, FixtureError> {
        let version = QdrantVersion::selected()?;
        let container = start_container(|| version.image().generic().with_exposed_port(REST_PORT.tcp()).into()).await?;
        let host = container.get_host().await?.to_string();
        let port = container.get_host_port_ipv4(REST_PORT).await?;
        let fixture = Self {
            container,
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

    pub fn version(&self) -> QdrantVersion {
        self.version
    }

    /// The no-auth login: an empty API key, which the driver sends as no
    /// header.
    pub fn credentials(&self) -> FixtureCredentials {
        FixtureCredentials::new("", "")
    }

    pub fn container(&self) -> &ContainerAsync<GenericImage> {
        &self.container
    }

    pub async fn exec(&self, command: &[&str]) -> Result<ExecOutput, FixtureError> {
        ExecOutput::run(&self.container, command).await
    }

    /// Poll `GET /readyz` until the server answers 200, which it does once
    /// its shards are ready.
    async fn wait_ready(&self, ready_timeout: Duration) -> Result<(), FixtureError> {
        let deadline = Instant::now() + ready_timeout;
        let request = ready_request(&self.host);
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
                let reason = format!("no answer within {} seconds", ready_timeout.as_secs());
                return Err(not_ready(&self.container, reason, last_reply).await);
            }
            tokio::time::sleep(READY_RETRY).await;
        }
    }
}

fn ready_request(host: &str) -> String {
    format!("GET /readyz HTTP/1.0\r\nHost: {host}\r\n\r\n")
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
    let body = reply
        .split_once("\r\n\r\n")
        .and_then(|(_, body)| body.lines().find(|line| !line.trim().is_empty()))
        .unwrap_or_default();
    match (status.is_empty(), body.is_empty()) {
        (true, _) => "an empty reply".to_owned(),
        (false, true) => status.to_owned(),
        (false, false) => format!("{status}: {body}"),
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
    fn the_ready_request_asks_readyz_over_http_1_0() {
        let request = ready_request("localhost");

        assert!(request.starts_with("GET /readyz HTTP/1.0\r\nHost: localhost\r\n"));
        assert!(request.ends_with("\r\n\r\n"));
    }

    #[test]
    fn only_an_http_status_line_yields_a_status() {
        assert_eq!(status_code("HTTP/1.0 200 OK\r\n\r\nall shards are ready"), Some(200));
        assert_eq!(status_code("HTTP/1.1 503 Service Unavailable\r\n\r\n"), Some(503));
        assert_eq!(status_code("not http\r\n"), None);
        assert_eq!(status_code(""), None);
    }

    #[test]
    fn a_non_200_reply_is_summarised_with_its_status() {
        assert_eq!(
            reply_summary("HTTP/1.0 503 Service Unavailable\r\n\r\nservice unavailable"),
            "HTTP/1.0 503 Service Unavailable: service unavailable"
        );
        assert_eq!(
            reply_summary("HTTP/1.0 500 Internal Server Error\r\n\r\n"),
            "HTTP/1.0 500 Internal Server Error"
        );
        assert_eq!(reply_summary(""), "an empty reply");
    }
}
