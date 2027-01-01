use std::time::Duration;

use testcontainers::core::IntoContainerPort;
use testcontainers::{ContainerAsync, GenericImage, ImageExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::container_report::{container_state, log_tail};
use crate::container_start::start_container;
use crate::{EtcdVersion, ExecOutput, FixtureError, ServerVersion};

const PORT: u16 = EtcdFixture::PORT;
const SERVICE: &str = "etcd";
const READY_TIMEOUT: Duration = Duration::from_secs(60);
// A connection that is accepted and never answered must not use up the deadline.
const READY_ATTEMPT: Duration = Duration::from_secs(5);
const READY_RETRY: Duration = Duration::from_millis(250);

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

    /// Poll `GET /health` until etcd answers 200, which it does once it
    /// serves requests. Docker accepts a connection to the mapped port
    /// before etcd listens, so a connect alone says nothing.
    async fn wait_ready(&self) -> Result<(), FixtureError> {
        let deadline = Instant::now() + READY_TIMEOUT;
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
                let reason = format!("no answer within {} seconds", READY_TIMEOUT.as_secs());
                return Err(not_ready(&self.container, reason, last_reply).await);
            }
            tokio::time::sleep(READY_RETRY).await;
        }
    }
}

fn health_request(host: &str) -> String {
    format!("GET /health HTTP/1.0\r\nHost: {host}\r\n\r\n")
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
    fn the_health_request_asks_over_http_1_0() {
        assert_eq!(
            health_request("localhost"),
            "GET /health HTTP/1.0\r\nHost: localhost\r\n\r\n"
        );
    }

    #[test]
    fn only_an_http_status_line_yields_a_status() {
        assert_eq!(
            status_code("HTTP/1.0 200 OK\r\n\r\n{\"health\":\"true\",\"reason\":\"\"}"),
            Some(200)
        );
        assert_eq!(status_code("HTTP/1.0 503 Service Unavailable\r\n\r\n"), Some(503));
        assert_eq!(status_code("not http\r\n"), None);
        assert_eq!(status_code(""), None);
    }

    #[test]
    fn a_non_200_reply_is_summarised_with_its_status() {
        assert_eq!(
            reply_summary("HTTP/1.0 503 Service Unavailable\r\n\r\n{\"health\":\"false\"}"),
            "HTTP/1.0 503 Service Unavailable: {\"health\":\"false\"}"
        );
        assert_eq!(reply_summary(""), "an empty reply");
    }
}
