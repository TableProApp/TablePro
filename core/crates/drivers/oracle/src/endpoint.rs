use std::sync::Arc;
use std::time::Duration;

use oracledb::{AUTH_MODE_SYSDBA, AUTH_MODE_SYSOPER, Config};
use rustls_pki_types::ServerName;
use secrecy::{ExposeSecret, SecretString};
use tablepro_core::{
    APPLICATION_NAME, ConfigError, ConnectEnvironment, Credentials, DriverError, LivenessPolicy, NetworkTarget,
    OracleLogin, OracleRole, TimeoutPhase, TlsFailure, Transport, WorkspaceSettings,
};
use tablepro_net::tls::build_client_config;
use tokio_util::sync::CancellationToken;

use crate::decode::RegionNames;
use crate::errors::{ends_connection, map_error, map_login_error};
use crate::link::OracleLink;
use crate::relay::Relay;
use crate::upstream::TlsPlan;

// Everything one target's connections share.
pub(crate) struct OracleEndpoint {
    transport: Arc<dyn Transport>,
    tls: Option<TlsPlan>,
    tls_server_name: String,
    username: String,
    password: SecretString,
    database: String,
    login: OracleLogin,
    driver_name: String,
    liveness: LivenessPolicy,
    lock_timeout: Duration,
    regions: Arc<RegionNames>,
}

impl OracleEndpoint {
    // Reads the certificate files, so it runs off the runtime.
    pub(crate) fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        settings: &WorkspaceSettings,
        environment: &ConnectEnvironment,
    ) -> Result<Self, DriverError> {
        let Credentials::Password { username, password } = &target.credentials else {
            return Err(ConfigError::AuthModeUnsupported.into());
        };
        let database = target.database.as_deref().map(str::trim).unwrap_or_default();
        if database.is_empty() {
            return Err(ConfigError::DatabaseRequired.into());
        }
        // It goes into a connect descriptor, where any of these would end the value or start another.
        if database
            .chars()
            .any(|c| matches!(c, '(' | ')' | '=' | '"' | '\'' | '\\' | '#') || c.is_whitespace() || c.is_control())
        {
            return Err(DriverError::DatabaseNotFound {
                database: database.to_owned(),
            });
        }
        Ok(Self {
            transport: target.transport.clone(),
            tls: tls_plan(target)?,
            tls_server_name: target.tls_server_name().to_owned(),
            username: username.clone(),
            password: password.clone(),
            database: database.to_owned(),
            login: target.options.oracle,
            driver_name: format!("{APPLICATION_NAME} : {}", environment.client_version),
            liveness,
            lock_timeout: settings.lock_timeout,
            regions: Arc::default(),
        })
    }

    #[cfg(feature = "debugger")]
    pub(crate) fn transport(&self) -> &dyn Transport {
        self.transport.as_ref()
    }

    // What this side insists on. A server may still ask for encryption by itself.
    #[cfg(feature = "debugger")]
    pub(crate) fn always_encrypts(&self) -> bool {
        self.tls.is_some() || self.login.encryption == tablepro_core::OracleEncryption::Required
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }

    // A blocked structure change reports the lock. Row changes have no such setting, so the statement's limit ends them.
    pub(crate) async fn open_workspace(&self, cancel: &CancellationToken) -> Result<OracleLink, DriverError> {
        let link = self.open(cancel).await?;
        let seconds = self.lock_timeout.as_secs().max(1);
        let setting = link.execute(format!("ALTER SESSION SET DDL_LOCK_TIMEOUT = {seconds}"));
        self.within_login(cancel, setting).await?;
        Ok(link)
    }

    // The crate's socket has no read timeout, so a server that went silent after the login is given up here.
    pub(crate) async fn within_login<T>(
        &self,
        cancel: &CancellationToken,
        work: impl Future<Output = Result<T, DriverError>>,
    ) -> Result<T, DriverError> {
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(DriverError::Cancelled),
            outcome = tokio::time::timeout(self.liveness.login_timeout, work) => outcome.unwrap_or(
                Err(DriverError::Timeout { phase: TimeoutPhase::Login, server_cancelled: false })
            ),
        }
    }

    pub(crate) async fn open(&self, cancel: &CancellationToken) -> Result<OracleLink, DriverError> {
        let relay = Arc::new(Relay::start(
            self.transport.clone(),
            self.tls.clone(),
            self.login.encryption,
        )?);
        let config = self.config(relay.address().port())?;
        let database = self.database.clone();
        let logging_in = tokio::task::spawn_blocking(move || {
            oracledb::connect(config).map_err(|error| map_login_error(&error, &database))
        });
        let limit = self.liveness.connect_timeout + self.liveness.login_timeout;
        let outcome = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(DriverError::Cancelled),
            outcome = tokio::time::timeout(limit, logging_in) => match outcome {
                Ok(Ok(outcome)) => outcome,
                Ok(Err(error)) => Err(DriverError::Protocol(format!("the login stopped: {error}"))),
                Err(_) => Err(DriverError::Timeout { phase: TimeoutPhase::Login, server_cancelled: false }),
            }
        };
        match outcome {
            Ok(client) => Ok(OracleLink::new(client, relay, self.regions.clone())),
            Err(error) => {
                let failure = relay.take_failure().filter(|_| ends_connection(&error));
                // The crate waits on its socket for as long as the relay holds it.
                relay.sever();
                match self.explain(failure.unwrap_or(error)).await {
                    lost @ DriverError::ConnectionLost { .. } if self.tls.is_none() => {
                        Err(self.refused_in_the_clear(lost).await)
                    }
                    error => Err(error),
                }
            }
        }
    }

    // A port that takes only TLS closes on a login in the clear without a word.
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

    // A stream that closed may be the transport's doing, which says more than a lost connection.
    pub(crate) async fn explain(&self, error: DriverError) -> DriverError {
        if !matches!(error, DriverError::ConnectionLost { .. }) {
            return error;
        }
        match self.transport.explain_closed_stream().await {
            Some(transport) => DriverError::Transport(transport),
            None => error,
        }
    }

    // A connection of its own answers whether the server is there, so a busy pool is never waited for.
    pub(crate) async fn check(&self, bound: Duration) -> Result<(), DriverError> {
        let checking = async { self.open(&CancellationToken::new()).await?.ping().await };
        match tokio::time::timeout(bound, checking).await {
            Ok(outcome) => outcome,
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            }),
        }
    }

    fn config(&self, port: u16) -> Result<Config, DriverError> {
        let config = Config::default()
            .set_credentials(&self.username, self.password.expose_secret())
            .set_driver_name(self.driver_name.clone())
            .set_transport_connect_timeout(Some(self.liveness.connect_timeout));
        let config = match self.login.role {
            OracleRole::Normal => config,
            OracleRole::SysDba => config.set_auth_mode(AUTH_MODE_SYSDBA),
            OracleRole::SysOper => config.set_auth_mode(AUTH_MODE_SYSOPER),
        };
        config
            .set_program(APPLICATION_NAME)
            .and_then(|config| config.set_connect_string(&self.descriptor(port)))
            .map_err(|error| map_error(&error))
    }

    fn descriptor(&self, port: u16) -> String {
        let key = match self.login.names_sid {
            true => "SID",
            false => "SERVICE_NAME",
        };
        format!(
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=127.0.0.1)(PORT={port}))(CONNECT_DATA=({key}={})))",
            self.database
        )
    }
}

fn tls_plan(target: &NetworkTarget) -> Result<Option<TlsPlan>, DriverError> {
    let Some(config) = build_client_config(&target.tls)? else {
        return Ok(None);
    };
    let server_name = ServerName::try_from(target.tls_server_name().to_owned())
        .map_err(|_| DriverError::Config(ConfigError::InvalidServerName))?;
    Ok(Some(TlsPlan {
        config,
        server_name,
        name_is_given: target.tls.server_name.is_some(),
    }))
}

#[cfg(test)]
#[cfg(feature = "debugger")]
mod tests {
    use tablepro_core::{NetworkEndpoint, NetworkOptions, OracleEncryption, TlsConfig};
    use tablepro_net::DirectTcpTransport;
    use tablepro_test_support::conformance::test_liveness;

    use super::*;

    fn endpoint(tls: TlsConfig, encryption: OracleEncryption) -> OracleEndpoint {
        let liveness = test_liveness();
        let address = NetworkEndpoint::new("db.example.com", 1521).unwrap();
        let mut options = NetworkOptions::default();
        options.oracle.encryption = encryption;
        let target = NetworkTarget {
            transport: Arc::new(DirectTcpTransport::new(address, &liveness)),
            credentials: Credentials::Password {
                username: "probe".to_owned(),
                password: SecretString::from("secret"),
            },
            database: Some("XE".to_owned()),
            tls,
            options,
        };
        let settings = WorkspaceSettings::workspace(false);
        OracleEndpoint::new(&target, liveness, &settings, &ConnectEnvironment::new("test")).unwrap()
    }

    #[test]
    fn tls_or_a_required_encryption_is_known_before_the_server_says_anything() {
        use OracleEncryption::{Accepted, Requested, Required};
        for (tls, encryption, expected) in [
            (TlsConfig::disabled(), Accepted, false),
            (TlsConfig::disabled(), Requested, false),
            (TlsConfig::disabled(), Required, true),
            (TlsConfig::verify_full(), Accepted, true),
        ] {
            assert_eq!(endpoint(tls, encryption).always_encrypts(), expected, "{encryption:?}");
        }
    }
}
