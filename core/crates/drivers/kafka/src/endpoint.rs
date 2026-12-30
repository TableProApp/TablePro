use std::sync::Arc;

use rskafka::client::{ClientBuilder, SaslConfig};
use rustls_pki_types::ServerName;
use secrecy::ExposeSecret;
use tablepro_core::{
    ConfigError, ConnectEnvironment, Credentials, DriverError, LivenessPolicy, LossPhase, NetworkTarget, TimeoutPhase,
    Transport,
};
use tablepro_net::tls::{TlsSetupError, build_client_config};
use tokio_rustls::TlsConnector;

use crate::client::KafkaClient;
use crate::errors::map_error;
use crate::relay::{Relay, RelayTls};

/// Everything needed to open a client to one cluster: the transport, the
/// TLS it negotiates to the broker, and the SASL login. Every client of a
/// connection opens from here.
pub(crate) struct KafkaEndpoint {
    transport: Arc<dyn Transport>,
    tls: Option<RelayTls>,
    sasl: Option<SaslConfig>,
    liveness: LivenessPolicy,
}

impl KafkaEndpoint {
    /// Reads the CA and client files, so it runs off the runtime.
    pub(crate) fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        _environment: &ConnectEnvironment,
    ) -> Result<Self, DriverError> {
        let sasl = sasl_config(&target.credentials)?;
        let tls = match build_client_config(&target.tls).map_err(setup_error)? {
            Some(config) => Some(RelayTls {
                connector: TlsConnector::from(config),
                server_name: ServerName::try_from(target.tls_server_name().to_owned())
                    .map_err(|_| ConfigError::InvalidServerName)?,
            }),
            None => None,
        };
        Ok(Self {
            transport: target.transport.clone(),
            tls,
            sasl,
            liveness,
        })
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }

    /// A new client. The relay dials the broker through the transport, so
    /// a failed handshake or a dead route is this client's error. rskafka
    /// learns the broker addresses from the bootstrap and dials them, so a
    /// cluster whose advertised listeners are not reachable from here
    /// cannot be read past the first broker (see docs/drivers/kafka.md).
    pub(crate) async fn open(&self) -> Result<KafkaClient, DriverError> {
        let relay = Relay::start(self.transport.clone(), self.tls.clone(), self.liveness.connect_timeout)
            .map_err(|error| DriverError::Protocol(format!("the relay socket could not open: {error}")))?;
        let mut builder = ClientBuilder::new(vec![relay.bootstrap()]);
        if let Some(sasl) = &self.sasl {
            builder = builder.sasl_config(sasl.clone());
        }
        let built = tokio::time::timeout(self.liveness.login_timeout, builder.build()).await;
        match built {
            Ok(Ok(client)) => Ok(KafkaClient::new(client)),
            Ok(Err(error)) => Err(self.explain(&relay, map_error(&error, LossPhase::Connect)).await),
            Err(_) => Err(self
                .explain(
                    &relay,
                    DriverError::Timeout {
                        phase: TimeoutPhase::Login,
                        server_cancelled: false,
                    },
                )
                .await),
        }
    }

    /// rskafka reports a closed socket for a relay that could not reach the
    /// broker. The relay's own reason, then the transport's, says more.
    async fn explain(&self, relay: &Relay, error: DriverError) -> DriverError {
        if let Some(noted) = relay.failure().take() {
            return noted;
        }
        if !matches!(error, DriverError::ConnectionLost { .. }) {
            return error;
        }
        match self.transport.explain_closed_stream().await {
            Some(transport) => DriverError::Transport(transport),
            None => error,
        }
    }
}

/// SASL from the login. A username and password are a SASL PLAIN login;
/// neither is a listener that takes no login. SCRAM is not offered yet.
fn sasl_config(credentials: &Credentials) -> Result<Option<SaslConfig>, DriverError> {
    let Credentials::Password { username, password } = credentials else {
        return Err(ConfigError::AuthModeUnsupported.into());
    };
    let username = username.trim();
    if username.is_empty() {
        return Ok(None);
    }
    // rskafka's own Credentials; the crate's SaslConfig::Plain is a tuple
    // variant. The full path keeps it apart from tablepro_core::Credentials.
    Ok(Some(SaslConfig::Plain(rskafka::client::Credentials::new(
        username.to_owned(),
        password.expose_secret().to_owned(),
    ))))
}

fn setup_error(error: TlsSetupError) -> DriverError {
    match error {
        TlsSetupError::Config(error) => DriverError::Config(error),
        other => DriverError::Tls {
            failure: tablepro_core::TlsFailure::Other,
            detail: other.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn password(username: &str, password: &str) -> Credentials {
        Credentials::Password {
            username: username.to_owned(),
            password: secrecy::SecretString::from(password.to_owned()),
        }
    }

    #[test]
    fn a_username_is_a_sasl_plain_login_and_none_is_a_plain_listener() {
        assert!(matches!(sasl_config(&password("svc", "s3cret")), Ok(Some(_))));
        assert!(matches!(sasl_config(&password("  ", "")), Ok(None)));
        assert!(sasl_config(&Credentials::Integrated).is_err());
    }
}
