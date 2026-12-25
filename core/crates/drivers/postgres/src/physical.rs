use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use secrecy::ExposeSecret;
use tablepro_core::{
    APPLICATION_NAME, ConfigError, Credentials, DriverError, LivenessPolicy, LossPhase, NetworkTarget, ServerInfo,
    TimeoutPhase, Transport, UnsupportedFeature,
};
use tokio_postgres::config::ChannelBinding;
use tokio_postgres::{CancelToken, Client, Config, SimpleQueryMessage};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::errors::{map_connect_error, map_error, transport_error};
use crate::server_product::{ServerProduct, cockroach_info};
use crate::tls::{PgTlsSetup, PgTlsStream};
use crate::transport_io::TransportIo;

/// The half of a physical connection that does the I/O. Whoever owns it
/// must poll it, or nothing the client sends ever reaches the server.
pub(crate) type PgRawConnection = tokio_postgres::Connection<TransportIo, PgTlsStream>;

/// Everything needed to open a physical connection to one server, and
/// to reach it again with a cancel request.
///
/// Every stream comes from the transport, so the driver never learns
/// whether the server is reached directly or through an SSH forward.
pub(crate) struct PgEndpoint {
    transport: Arc<dyn Transport>,
    config: Config,
    tls: PgTlsSetup,
    liveness: LivenessPolicy,
}

impl PgEndpoint {
    pub(crate) fn new(target: &NetworkTarget, liveness: LivenessPolicy) -> Result<Self, DriverError> {
        let Credentials::Password { username, password } = &target.credentials else {
            return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
        };
        let tls = PgTlsSetup::new(&target.tls, target.tls_server_name())?;
        let mut config = Config::new();
        config
            .user(username)
            .password(password.expose_secret())
            .application_name(APPLICATION_NAME)
            .channel_binding(match target.options.channel_binding {
                true => ChannelBinding::Require,
                false => ChannelBinding::Prefer,
            })
            .ssl_mode(tls.ssl_mode());
        if let Some(database) = target.database.as_deref().filter(|name| !name.is_empty()) {
            config.dbname(database);
        }
        Ok(Self {
            transport: target.transport.clone(),
            config,
            tls,
            liveness,
        })
    }

    /// The same server, login and TLS, opening connections in `database`.
    pub(crate) fn in_database(&self, database: &str) -> Self {
        let mut config = self.config.clone();
        config.dbname(database);
        self.with_config(config)
    }

    /// The same server, opening sessions whose transactions are read-only
    /// unless they say otherwise. It goes in the startup message, so RESET
    /// ALL goes back to it. For CockroachDB: a pooler in front of
    /// PostgreSQL may refuse the parameter.
    pub(crate) fn read_only_by_default(&self) -> Self {
        let mut config = self.config.clone();
        config.options("-c default_transaction_read_only=on");
        self.with_config(config)
    }

    fn with_config(&self, config: Config) -> Self {
        Self {
            transport: self.transport.clone(),
            config,
            tls: self.tls.clone(),
            liveness: self.liveness,
        }
    }

    pub(crate) fn database(&self) -> Option<&str> {
        self.config.get_dbname()
    }

    /// The database a login opens: the one named, or else the server's
    /// default, a database named after the user.
    fn login_database(&self) -> &str {
        self.config
            .get_dbname()
            .or_else(|| self.config.get_user())
            .unwrap_or_default()
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }

    /// Open a physical connection: a stream from the transport, then the
    /// startup and login under the login timeout. `cancel` abandons
    /// either step.
    pub(crate) async fn open(&self, cancel: &CancellationToken) -> Result<(Client, PgRawConnection), DriverError> {
        let opening = async {
            let stream = self.transport.open().await.map_err(transport_error)?;
            self.login(TransportIo::new(stream)).await
        };
        tokio::select! {
            () = cancel.cancelled() => Err(DriverError::Cancelled),
            opened = opening => opened,
        }
    }

    async fn login(&self, stream: TransportIo) -> Result<(Client, PgRawConnection), DriverError> {
        let (connector, handshake_started) = self.tls.connector();
        let login = self.config.connect_raw(stream, connector);
        match tokio::time::timeout(self.liveness.login_timeout, login).await {
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Login,
                server_cancelled: false,
            }),
            Ok(Ok(connected)) => Ok(connected),
            Ok(Err(error)) => {
                let started = handshake_started.load(Ordering::SeqCst);
                let mapped = map_connect_error(&error, self.login_database(), self.tls.required(), started);
                Err(self.explain(mapped).await)
            }
        }
    }

    /// Ask the server to stop whatever the connection behind `token` is
    /// running. The request goes over a stream of its own, because the
    /// connection it names is busy.
    ///
    /// It returns once the server has acted on the request. The request
    /// names the backend, not the statement, so one the server reads
    /// after the statement ended cancels the next statement sent there.
    /// A backend that is idle when the signal arrives ignores it.
    pub(crate) async fn cancel_request(&self, token: &CancelToken) -> Result<(), DriverError> {
        let stream = TransportIo::awaiting_close(self.transport.open().await.map_err(transport_error)?);
        let (connector, _) = self.tls.connector();
        token
            .cancel_query_raw(stream, connector)
            .await
            .map_err(|error| map_error(&error))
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

    /// Run one statement on a connection of its own, which the caller
    /// drives by polling this.
    pub(crate) async fn run_alone(&self, sql: String) -> Result<(), DriverError> {
        let (client, connection) = self.open(&CancellationToken::new()).await?;
        let mut connection = std::pin::pin!(connection);
        let mut asking = std::pin::pin!(client.simple_query(&sql));
        tokio::select! {
            biased;
            answered = &mut asking => answered.map(|_| ()).map_err(|error| map_error(&error)),
            _ = &mut connection => Err(DriverError::ConnectionLost {
                during: LossPhase::Statement,
            }),
        }
    }

    /// Open a connection of its own and ask it one trivial question,
    /// within `bound`. This is the probe that never waits for a pool.
    pub(crate) async fn check(&self, bound: Duration, tracker: &TaskTracker) -> Result<(), DriverError> {
        let checking = async {
            let (client, connection) = self.open(&CancellationToken::new()).await?;
            let driving = tracker.spawn(async move {
                let _ = connection.await;
            });
            let answered = client.simple_query("SELECT 1").await.map_err(|error| map_error(&error));
            drop(client);
            driving.abort();
            answered.map(|_| ())
        };
        match tokio::time::timeout(bound, checking).await {
            Ok(outcome) => outcome,
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            }),
        }
    }
}

/// What the server says it is, read once at connect.
pub(crate) async fn server_info(client: &Client) -> Result<ServerInfo, DriverError> {
    let messages = client
        .simple_query(
            "SELECT pg_catalog.current_setting('server_version_num'), pg_catalog.current_setting('server_version'), \
             pg_catalog.version()",
        )
        .await
        .map_err(|error| map_error(&error))?;
    let row = messages.iter().find_map(|message| match message {
        SimpleQueryMessage::Row(row) => Some(row),
        _ => None,
    });
    let number = row.and_then(|row| row.get(0)).and_then(|text| text.parse::<u32>().ok());
    let version = row.and_then(|row| row.get(1)).unwrap_or_default().to_owned();
    let report = row.and_then(|row| row.get(2)).unwrap_or_default();
    let Some(number) = number else {
        return Err(DriverError::Protocol(
            "the server did not report server_version_num".to_owned(),
        ));
    };
    check_server_version(number)?;
    if ServerProduct::of_report(report).is_cockroach() {
        return Ok(cockroach_info(report));
    }
    let (major, minor) = split_version_number(number);
    let release = release_of(&version).to_owned();
    Ok(ServerInfo::new("PostgreSQL", version, major, minor, 0).with_release(release))
}

/// A packager's `--with-extra-version` text follows the release after a
/// space, as in `16.4 (Debian 16.4-1.pgdg120+1)`.
fn release_of(server_version: &str) -> &str {
    server_version.split_whitespace().next().unwrap_or_default()
}

// The oldest release the catalog reads are written for. 9.6 has no
// identity columns, no declarative partitions and no `pg_sequences`.
const MIN_SERVER_VERSION_NUM: u32 = 100_000;

/// Refuse a server older than the catalog reads, before any of them runs.
fn check_server_version(number: u32) -> Result<(), DriverError> {
    if number < MIN_SERVER_VERSION_NUM {
        return Err(DriverError::Unsupported {
            feature: UnsupportedFeature::MinimumVersion {
                required: "PostgreSQL 10",
            },
        });
    }
    Ok(())
}

/// `server_version_num` is major * 10000 + minor from PostgreSQL 10 on,
/// which is two numbers: there is no patch to read.
fn split_version_number(number: u32) -> (u32, u32) {
    (number / 10_000, number % 10_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_before_10_is_refused() {
        assert!(matches!(
            check_server_version(90_624),
            Err(DriverError::Unsupported {
                feature: UnsupportedFeature::MinimumVersion {
                    required: "PostgreSQL 10"
                }
            })
        ));
        assert!(check_server_version(100_000).is_ok());
        assert!(check_server_version(120_022).is_ok());
    }

    #[test]
    fn version_numbers_split_into_major_and_minor() {
        assert_eq!(split_version_number(130_016), (13, 16));
        assert_eq!(split_version_number(180_000), (18, 0));
    }

    #[test]
    fn the_release_leaves_out_the_packagers_text() {
        assert_eq!(release_of("16.4 (Debian 16.4-1.pgdg120+1)"), "16.4");
        assert_eq!(release_of("17.2"), "17.2");
        assert_eq!(release_of("18beta1"), "18beta1");
        assert_eq!(release_of(""), "");
    }
}
