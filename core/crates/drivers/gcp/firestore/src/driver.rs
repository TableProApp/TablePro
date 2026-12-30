use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use secrecy::ExposeSecret;
use tablepro_core::{
    APPLICATION_NAME, ConnectOptions, ConnectTarget, Connection, Credentials, DatabaseDriver, DriverCapabilities,
    DriverError, ServerDiagnostics, UnsupportedFeature,
};
use tablepro_gcp_auth::{AuthError, TokenProvider};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;

/// Firebase Cloud Firestore. First-pass scaffold: the connect dialog and
/// the registry know the engine, and credentials resolve through
/// `tablepro-gcp-auth`, but reading collections over the Firestore API is
/// not implemented yet.
#[derive(Debug, Default, Clone, Copy)]
pub struct FirestoreDriver;

#[async_trait]
impl DatabaseDriver for FirestoreDriver {
    fn id(&self) -> &'static str {
        "firestore"
    }

    fn display_name(&self) -> &'static str {
        "Firestore"
    }

    fn capabilities(&self) -> &'static DriverCapabilities {
        &CAPABILITIES
    }

    async fn connect(
        &self,
        options: ConnectOptions,
        _cancel: CancellationToken,
    ) -> Result<Arc<dyn Connection>, DriverError> {
        let ConnectTarget::Network(target) = &options.target else {
            return Err(DriverError::Unsupported {
                feature: UnsupportedFeature::DatabaseFile,
            });
        };
        if let Some(tls) = CAPABILITIES.tls.as_ref() {
            target.tls.validate(tls, target.transport.kind().class())?;
        }
        let agent = format!("{APPLICATION_NAME}/{}", options.environment.client_version);
        let _auth = resolve_credentials(&target.credentials, &agent)?;
        Err(DriverError::reported(ServerDiagnostics::new(
            None,
            "the Firestore driver is a first-pass scaffold; reading documents is not implemented yet",
        )))
    }
}

fn resolve_credentials(credentials: &Credentials, agent: &str) -> Result<Arc<TokenProvider>, DriverError> {
    let path = match credentials {
        Credentials::Password { password, .. } => password.expose_secret().trim().to_owned(),
        Credentials::Integrated => String::new(),
        Credentials::AccessToken(_) => {
            return Err(DriverError::Unsupported {
                feature: UnsupportedFeature::AuthPlugin,
            });
        }
    };
    let provider = if path.is_empty() {
        TokenProvider::from_adc(agent)
    } else {
        TokenProvider::from_file(Path::new(&path), agent)
    };
    provider.map_err(from_auth)
}

fn from_auth(error: AuthError) -> DriverError {
    DriverError::reported(ServerDiagnostics::new(None, error.to_string()))
}
