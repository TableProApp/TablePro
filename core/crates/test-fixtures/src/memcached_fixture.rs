use std::time::Duration;

use testcontainers::core::IntoContainerPort;
use testcontainers::{ContainerAsync, ContainerRequest, GenericImage, ImageExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::container_file::with_files;
use crate::container_report::{container_state, log_tail};
use crate::container_start::start_container;
use crate::{ContainerFile, FixtureCredentials, FixtureError, MemcachedVersion, ServerVersion};

const PORT: u16 = MemcachedFixture::PORT;
const AUTH_USER: &str = "tablepro";
const AUTH_FILE: &str = "/etc/tablepro/memcached.auth";
const SERVICE: &str = "memcached";
const READY_TIMEOUT: Duration = Duration::from_secs(60);
// A connection that is accepted and never answered must not use up the deadline.
const READY_ATTEMPT: Duration = Duration::from_secs(5);
const READY_RETRY: Duration = Duration::from_millis(250);

/// A Memcached server that takes the text protocol's ASCII login. It starts
/// with `-Y` against an auth file holding one account, `tablepro`, whose
/// password the fixture generates. The driver always sends a password, so
/// the server always asks for one.
pub struct MemcachedFixture {
    container: ContainerAsync<GenericImage>,
    password: String,
    host: String,
    port: u16,
    version: MemcachedVersion,
}

impl MemcachedFixture {
    pub const PORT: u16 = 11_211;

    pub async fn start() -> Result<Self, FixtureError> {
        let password = FixtureCredentials::generate_password();
        let version = MemcachedVersion::selected()?;
        let files = Self::files(&password);
        let container = start_container(|| {
            let request: ContainerRequest<GenericImage> = version
                .image()
                .generic()
                .with_exposed_port(PORT.tcp())
                .with_cmd(["memcached".to_owned(), "-Y".to_owned(), AUTH_FILE.to_owned()]);
            with_files(request, files.clone())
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
        fixture.wait_ready().await?;
        Ok(fixture)
    }

    /// The ASCII auth file: one `user:password` line the server checks each
    /// login against.
    pub fn files(password: &str) -> Vec<ContainerFile> {
        vec![ContainerFile::readable(AUTH_FILE, format!("{AUTH_USER}:{password}\n"))]
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn version(&self) -> MemcachedVersion {
        self.version
    }

    /// The account the auth file holds, the only login the server takes.
    pub fn credentials(&self) -> FixtureCredentials {
        FixtureCredentials::new(AUTH_USER, &self.password)
    }

    pub fn container(&self) -> &ContainerAsync<GenericImage> {
        &self.container
    }

    /// The server answers `version` once it is up. While a login is owed `-Y`
    /// answers `CLIENT_ERROR unauthenticated`, which still proves it listens.
    async fn wait_ready(&self) -> Result<(), FixtureError> {
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            let last_reply = match tokio::time::timeout(READY_ATTEMPT, probe(&self.host, self.port)).await {
                Ok(Ok(reply)) if answered(&reply) => return Ok(()),
                Ok(Ok(reply)) => reply,
                Ok(Err(error)) => error.to_string(),
                Err(_) => format!("no reply within {} seconds", READY_ATTEMPT.as_secs()),
            };
            if !self.container.is_running().await? {
                return Err(self.not_ready("the container exited", last_reply).await);
            }
            if Instant::now() >= deadline {
                let reason = format!("no answer within {} seconds", READY_TIMEOUT.as_secs());
                return Err(self.not_ready(reason, last_reply).await);
            }
            tokio::time::sleep(READY_RETRY).await;
        }
    }

    async fn not_ready(&self, reason: impl Into<String>, last_reply: String) -> FixtureError {
        FixtureError::ContainerNotReady {
            service: SERVICE,
            reason: reason.into(),
            last_reply,
            state: container_state(&self.container).await,
            logs: log_tail(&self.container).await,
        }
    }
}

/// Opens a link, asks `version`, and returns the line the server sent.
async fn probe(host: &str, port: u16) -> std::io::Result<String> {
    let mut stream = TcpStream::connect((host, port)).await?;
    stream.write_all(b"version\r\n").await?;
    let mut reply = [0_u8; 128];
    let read = stream.read(&mut reply).await?;
    Ok(String::from_utf8_lossy(&reply[..read]).trim().to_owned())
}

/// A reply opening with an uppercase ASCII letter is the server answering:
/// `VERSION ...` with no login owed, `CLIENT_ERROR ...` with one.
fn answered(reply: &str) -> bool {
    reply.bytes().next().is_some_and(|byte| byte.is_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_auth_file_holds_one_user_line() {
        let files = MemcachedFixture::files("secret");

        assert_eq!(files.len(), 1);
        assert_eq!(files[0].target(), AUTH_FILE);
        assert_eq!(files[0].mode(), ContainerFile::READABLE);
        assert_eq!(String::from_utf8_lossy(files[0].contents()), "tablepro:secret\n");
    }

    #[test]
    fn only_a_reply_that_opens_with_a_capital_is_the_server() {
        assert!(answered("VERSION 1.6.45"));
        assert!(answered("CLIENT_ERROR unauthenticated"));
        assert!(!answered(""));
        assert!(!answered(" leading space"));
    }
}
