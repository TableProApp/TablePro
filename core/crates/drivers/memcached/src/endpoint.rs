use std::future::Future;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use rustls_pki_types::ServerName;
use secrecy::{ExposeSecret, SecretString};
use tablepro_core::{
    ConfigError, ConnectEnvironment, Credentials, DriverError, ErrorCategory, LivenessPolicy, LossPhase, NetworkTarget,
    ServerInfo, TimeoutPhase, TlsFailure, Transport, TransportError, TransportStream,
};
use tablepro_net::tls::{CertificateRequests, TlsSetupError, build_client_config};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::TlsConnector;

use crate::link::{Link, UNBOUNDED_LINES};
use crate::protocol::{Command, Reply, StorageVerb};
use crate::server_version;
use crate::tls_watch::{TlsFailureSlot, TlsWatch};

/// Everything needed to open a link to one server: the transport, the
/// TLS it negotiates and the login. Every link of a connection, its
/// editor sessions and its exports included, opens from here.
pub(crate) struct MemcachedEndpoint {
    transport: Arc<dyn Transport>,
    tls: Option<TlsSetup>,
    tls_server_name: String,
    username: String,
    password: SecretString,
    liveness: LivenessPolicy,
}

struct TlsSetup {
    connector: TlsConnector,
    server_name: ServerName<'static>,
    certificate_requests: CertificateRequests,
}

impl MemcachedEndpoint {
    /// Reads the CA and client files, so it runs off the runtime.
    pub(crate) fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        _environment: &ConnectEnvironment,
    ) -> Result<Self, DriverError> {
        let (username, password) = password_login(&target.credentials)?;
        let tls = match build_client_config(&target.tls).map_err(setup_error)? {
            Some(mut config) => Some(TlsSetup {
                certificate_requests: CertificateRequests::watch(&mut config),
                connector: TlsConnector::from(config),
                server_name: ServerName::try_from(target.tls_server_name().to_owned())
                    .map_err(|_| ConfigError::InvalidServerName)?,
            }),
            None => None,
        };
        Ok(Self {
            transport: target.transport.clone(),
            tls,
            tls_server_name: target.tls_server_name().to_owned(),
            username: username.trim().to_owned(),
            password: password.clone(),
            liveness,
        })
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }

    /// A new link, its stream opened and wrapped in TLS, logged in where
    /// the server asks for a login.
    pub(crate) async fn open(&self) -> Result<Link, DriverError> {
        let slot = TlsFailureSlot::default();
        let attempt = self.tls.as_ref().map(|tls| tls.certificate_requests.attempt());
        let opened = self.open_inner(&slot).await;
        match (opened, slot.get()) {
            (Err(DriverError::ConnectionLost { .. }), Some((failure, detail))) => {
                Err(DriverError::Tls { failure, detail })
            }
            (Err(lost @ DriverError::ConnectionLost { .. }), None) if self.tls.is_none() => {
                Err(self.refused_in_the_clear(lost).await)
            }
            (Err(error), None) => Err(match attempt {
                Some(attempt) => attempt.explain(error),
                None => error,
            }),
            (opened, _) => opened,
        }
    }

    async fn open_inner(&self, slot: &TlsFailureSlot) -> Result<Link, DriverError> {
        let stream = self.stream(slot).await?;
        let mut link = Link::new(stream);
        self.authenticate(&mut link).await?;
        Ok(link)
    }

    /// Default Memcached answers `version` straight away. A server
    /// started with `-Y` refuses it as `CLIENT_ERROR unauthenticated`
    /// until a `set` carries the user and password, which any other
    /// server would store as an ordinary item, so it is sent only after
    /// a refusal.
    async fn authenticate(&self, link: &mut Link) -> Result<(), DriverError> {
        match self
            .within_login(link.exchange(&Command::Version, UNBOUNDED_LINES))
            .await?
        {
            Ok(_) => return Ok(()),
            Err(error) if error.category() == ErrorCategory::Authentication => {}
            Err(error) => return Err(error),
        }
        if self.username.is_empty() {
            return Err(DriverError::auth(None));
        }
        let value = format!("{} {}", self.username, self.password.expose_secret()).into_bytes();
        let login = Command::Store {
            verb: StorageVerb::Set,
            key: b"tablepro".to_vec(),
            flags: 0,
            exptime: 0,
            value,
        };
        match self.within_login(link.exchange(&login, UNBOUNDED_LINES)).await? {
            Ok(Reply::Status(line)) if line == "STORED" => Ok(()),
            _ => Err(DriverError::auth(None)),
        }
    }

    /// What the server is, asked on `link`.
    pub(crate) async fn server_info(&self, link: &mut Link) -> Result<ServerInfo, DriverError> {
        match self
            .within_login(link.exchange(&Command::Version, UNBOUNDED_LINES))
            .await?
        {
            Ok(Reply::Status(line)) => Ok(server_version::server_info(&line)),
            // A login that may not ask connects without a version.
            _ => Ok(server_version::unknown()),
        }
    }

    async fn within_login<T>(&self, work: impl Future<Output = T>) -> Result<T, DriverError> {
        tokio::time::timeout(self.liveness.login_timeout, work)
            .await
            .map_err(|_| DriverError::Timeout {
                phase: TimeoutPhase::Login,
                server_cancelled: false,
            })
    }

    /// A stream that closed may be the transport's doing, such as an SSH
    /// master that exited, which says more than "connection lost".
    pub(crate) async fn explain(&self, error: DriverError) -> DriverError {
        if !matches!(error, DriverError::ConnectionLost { .. }) {
            return error;
        }
        match self.transport.explain_closed_stream().await {
            Some(transport) => DriverError::Transport(transport),
            None => error,
        }
    }

    // A server that takes only TLS drops a login in the clear unanswered, which a handshake of its own tells apart.
    async fn refused_in_the_clear(&self, lost: DriverError) -> DriverError {
        let within = self.liveness.login_timeout;
        if !tablepro_net::tls::serves_tls(self.transport.as_ref(), &self.tls_server_name, within).await {
            return lost;
        }
        DriverError::Tls {
            failure: TlsFailure::ServerRequiresTls,
            detail: lost.to_string(),
        }
    }

    async fn stream(&self, slot: &TlsFailureSlot) -> Result<Box<dyn TransportStream>, DriverError> {
        let bound = self.liveness.connect_timeout;
        let stream = match tokio::time::timeout(bound, self.transport.open()).await {
            Err(_) => {
                return Err(TransportError::Timeout {
                    phase: TimeoutPhase::Connect,
                }
                .into());
            }
            Ok(opened) => opened?,
        };
        let Some(tls) = &self.tls else {
            return Ok(stream);
        };
        let handshake = tls.connector.connect(tls.server_name.clone(), stream);
        match tokio::time::timeout(bound, handshake).await {
            // A server without TLS reads the hello as a command and waits for its newline.
            Err(_) => Err(if answers_in_the_clear(self.transport.as_ref(), bound).await {
                DriverError::Tls {
                    failure: TlsFailure::ServerRefusedTls,
                    detail: "the server answered a plain version".to_owned(),
                }
            } else {
                DriverError::Timeout {
                    phase: TimeoutPhase::Connect,
                    server_cancelled: false,
                }
            }),
            Ok(Err(error)) => Err(self.explain(handshake_error(&error)).await),
            Ok(Ok(stream)) => Ok(Box::new(TlsWatch::new(stream, slot.clone()))),
        }
    }
}

/// Whether the server answers a plain `version` with a text reply, on a
/// stream of its own that carries nothing else.
async fn answers_in_the_clear(transport: &dyn Transport, within: Duration) -> bool {
    let asking = async {
        let mut stream = transport.open().await.ok()?;
        stream.write_all(b"version\r\n").await.ok()?;
        let mut first = [0_u8; 1];
        stream.read_exact(&mut first).await.ok()?;
        // Memcached answers `VERSION ...` or an `ERROR`/`CLIENT_ERROR`
        // line, each an uppercase ASCII letter.
        Some(first[0].is_ascii_uppercase())
    };
    matches!(tokio::time::timeout(within, asking).await, Ok(Some(true)))
}

fn handshake_error(error: &io::Error) -> DriverError {
    match tablepro_net::tls::classify(error) {
        Some((failure, detail)) => DriverError::Tls { failure, detail },
        None if matches!(
            error.kind(),
            io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe
        ) =>
        {
            DriverError::Tls {
                failure: TlsFailure::ServerRefusedTls,
                detail: error.to_string(),
            }
        }
        None => DriverError::ConnectionLost {
            during: LossPhase::Connect,
        },
    }
}

fn setup_error(error: TlsSetupError) -> DriverError {
    match error {
        TlsSetupError::Config(error) => DriverError::Config(error),
        TlsSetupError::ClientIdentity(error) => DriverError::Tls {
            failure: TlsFailure::ClientIdentityInvalid,
            detail: error.to_string(),
        },
        other => DriverError::Tls {
            failure: TlsFailure::Other,
            detail: other.to_string(),
        },
    }
}

// Memcached's login carries a username and password, so no other auth mode has anything to send.
fn password_login(credentials: &Credentials) -> Result<(&str, &SecretString), ConfigError> {
    match credentials {
        Credentials::Password { username, password } => Ok((username, password)),
        _ => Err(ConfigError::AuthModeUnsupported),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_that_hangs_up_on_the_hello_refused_tls() {
        let error = handshake_error(&io::Error::new(io::ErrorKind::UnexpectedEof, "eof"));

        assert!(
            matches!(
                error,
                DriverError::Tls {
                    failure: TlsFailure::ServerRefusedTls,
                    ..
                }
            ),
            "{error:?}"
        );
    }

    #[test]
    fn only_password_credentials_pass_the_check() {
        assert!(matches!(
            password_login(&Credentials::Integrated),
            Err(ConfigError::AuthModeUnsupported)
        ));
        assert!(matches!(
            password_login(&Credentials::AccessToken(SecretString::from("token".to_owned()))),
            Err(ConfigError::AuthModeUnsupported)
        ));
        assert!(
            password_login(&Credentials::Password {
                username: "user".to_owned(),
                password: SecretString::from("secret".to_owned()),
            })
            .is_ok()
        );
    }
}
