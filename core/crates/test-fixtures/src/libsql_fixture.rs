use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rcgen::{KeyPair, PKCS_ED25519, SigningKey as _};
use testcontainers::core::IntoContainerPort;
use testcontainers::{ContainerAsync, ContainerRequest, GenericImage, ImageExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::container_report::{container_state, log_tail};
use crate::container_start::start_container;
use crate::tls_front::TlsFront;
use crate::tls_server::ClientCertificate;
use crate::{ExecOutput, FixtureError, LibsqlVersion, ServerVersion, TestPki};

const PORT: u16 = 8080;
const SERVICE: &str = "libsql";
const READY_TIMEOUT: Duration = Duration::from_secs(60);
const READY_ATTEMPT: Duration = Duration::from_secs(5);
const READY_RETRY: Duration = Duration::from_millis(250);

/// How long the server is watched to say whether it is working, and the
/// processor ticks, of a hundredth of a second, that say it is. One
/// statement takes a whole processor, and an idle server a tick or two.
const BUSY_WINDOW: Duration = Duration::from_millis(300);
const BUSY_TICKS: u64 = 10;

/// A libSQL server that takes only a token signed by the fixture's key.
/// It speaks plain HTTP. The TLS fixtures put a proxy in front of it,
/// which is how the server is deployed.
pub struct LibsqlFixture {
    container: ContainerAsync<GenericImage>,
    token: String,
    host: String,
    port: u16,
    pki: TestPki,
    tls: Option<TlsFronts>,
    version: LibsqlVersion,
}

struct TlsFronts {
    open: TlsFront,
    certificate_only: TlsFront,
}

impl LibsqlFixture {
    pub async fn start() -> Result<Self, FixtureError> {
        Self::launch(TestPki::generate()?).await
    }

    /// The server behind two TLS ports: one for any client, and one for a
    /// client that presents a certificate the CA issued.
    pub async fn start_tls() -> Result<Self, FixtureError> {
        Self::launch(TestPki::generate()?).await?.behind_tls().await
    }

    /// `start_tls` with a self-signed server certificate.
    pub async fn start_tls_self_signed() -> Result<Self, FixtureError> {
        Self::launch(TestPki::generate_self_signed()?).await?.behind_tls().await
    }

    async fn launch(pki: TestPki) -> Result<Self, FixtureError> {
        let version = LibsqlVersion::selected()?;
        let key = KeyPair::generate_for(&PKCS_ED25519)?;
        let public_key = URL_SAFE_NO_PAD.encode(key.public_key_raw());
        let container = start_container(|| {
            ContainerRequest::from(version.image().generic().with_exposed_port(PORT.tcp()))
                .with_env_var("SQLD_AUTH_JWT_KEY", public_key.clone())
        })
        .await?;
        let host = container.get_host().await?.to_string();
        let port = container.get_host_port_ipv4(PORT).await?;
        let fixture = Self {
            token: signed_token(&key)?,
            container,
            host,
            port,
            pki,
            tls: None,
            version,
        };
        fixture.wait_ready().await?;
        Ok(fixture)
    }

    async fn behind_tls(mut self) -> Result<Self, FixtureError> {
        let behind = (self.host.clone(), self.port);
        self.tls = Some(TlsFronts {
            open: TlsFront::start(&self.pki, ClientCertificate::Optional, behind.clone()).await?,
            certificate_only: TlsFront::start(&self.pki, ClientCertificate::Required, behind).await?,
        });
        Ok(self)
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The TLS port on `localhost`, which a TLS fixture has.
    pub fn tls_port(&self) -> Option<u16> {
        self.tls.as_ref().map(|tls| tls.open.port())
    }

    /// The TLS port that takes only a client with a certificate.
    pub fn certificate_port(&self) -> Option<u16> {
        self.tls.as_ref().map(|tls| tls.certificate_only.port())
    }

    /// What signs a client in.
    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn pki(&self) -> &TestPki {
        &self.pki
    }

    pub fn version(&self) -> LibsqlVersion {
        self.version
    }

    pub async fn exec(&self, command: &[&str]) -> Result<ExecOutput, FixtureError> {
        ExecOutput::run(&self.container, command).await
    }

    /// Whether the server is running something. It lists no statements,
    /// so its processor time says it.
    pub async fn is_busy(&self) -> Result<bool, FixtureError> {
        let before = self.processor_ticks().await?;
        tokio::time::sleep(BUSY_WINDOW).await;
        let after = self.processor_ticks().await?;
        Ok(after.saturating_sub(before) >= BUSY_TICKS)
    }

    async fn processor_ticks(&self) -> Result<u64, FixtureError> {
        let stat = self.exec(&["cat", "/proc/1/stat"]).await?.stdout_text();
        processor_ticks(&stat)
            .ok_or_else(|| std::io::Error::other(format!("the server's process state read {stat:?}")).into())
    }

    async fn wait_ready(&self) -> Result<(), FixtureError> {
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            let last_reply = match tokio::time::timeout(READY_ATTEMPT, health(&self.host, self.port)).await {
                Ok(Ok(reply)) if reply.starts_with("HTTP/1.0 200") || reply.starts_with("HTTP/1.1 200") => {
                    return Ok(());
                }
                Ok(Ok(reply)) => reply.lines().next().unwrap_or("an empty reply").to_owned(),
                Ok(Err(error)) => error.to_string(),
                Err(_) => format!("no reply within {} seconds", READY_ATTEMPT.as_secs()),
            };
            let running = self.container.is_running().await?;
            if !running || Instant::now() >= deadline {
                let reason = match running {
                    true => format!("no answer within {} seconds", READY_TIMEOUT.as_secs()),
                    false => "the container exited".to_owned(),
                };
                return Err(FixtureError::ContainerNotReady {
                    service: SERVICE,
                    reason,
                    last_reply,
                    state: container_state(&self.container).await,
                    logs: log_tail(&self.container).await,
                });
            }
            tokio::time::sleep(READY_RETRY).await;
        }
    }
}

/// A token as Turso issues one: an EdDSA JWT, here with every right and
/// no expiry.
fn signed_token(key: &KeyPair) -> Result<String, FixtureError> {
    let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"EdDSA","typ":"JWT"}"#);
    let claims = URL_SAFE_NO_PAD.encode(r#"{"a":"rw"}"#);
    let signed = format!("{header}.{claims}");
    let signature = URL_SAFE_NO_PAD.encode(key.sign(signed.as_bytes())?);
    Ok(format!("{signed}.{signature}"))
}

async fn health(host: &str, port: u16) -> std::io::Result<String> {
    let mut stream = TcpStream::connect((host, port)).await?;
    let request = format!("GET /health HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).await?;
    Ok(String::from_utf8_lossy(&reply).into_owned())
}

/// `utime` and `stime` of `/proc/<pid>/stat`, the fourteenth and
/// fifteenth fields. The second is the program's name, which may hold
/// spaces and ends at the last bracket.
fn processor_ticks(stat: &str) -> Option<u64> {
    let (_, fields) = stat.rsplit_once(')')?;
    let mut fields = fields.split_whitespace().skip(11);
    Some(fields.next()?.parse::<u64>().ok()? + fields.next()?.parse::<u64>().ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processor_time_is_read_past_the_programs_name() {
        let stat = "1 (sqld (a) b) S 0 1 1 0 -1 4194560 2210 0 3 0 120 34 0 0 20 0 14 0 1031 0";

        assert_eq!(processor_ticks(stat), Some(154));
        assert_eq!(processor_ticks("1 (sqld) S 0"), None);
    }
}
