use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use secrecy::ExposeSecret;
use tablepro_core::{
    APPLICATION_NAME, ConnectOptions, ConnectTarget, Connection, Credentials, DatabaseDriver, DriverCapabilities,
    DriverError, EngineCategory, ServerDiagnostics, UnsupportedFeature,
};
use tablepro_gcp_auth::{AuthError, TokenProvider};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;

/// Google Cloud Bigtable. First-pass scaffold: the connect dialog and the
/// registry know the engine, and credentials resolve through
/// `tablepro-gcp-auth`, but reading rows over the Bigtable gRPC/HTTP data
/// API is not implemented yet.
#[derive(Debug, Default, Clone, Copy)]
pub struct BigtableDriver;

#[async_trait]
impl DatabaseDriver for BigtableDriver {
    fn id(&self) -> &'static str {
        "bigtable"
    }

    fn display_name(&self) -> &'static str {
        "Bigtable"
    }

    fn capabilities(&self) -> &'static DriverCapabilities {
        &CAPABILITIES
    }

    fn category(&self) -> EngineCategory {
        EngineCategory::WideColumn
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
            "the Bigtable driver is a first-pass scaffold; reading rows is not implemented yet",
        )))
    }
}

/// First pass: the password field carries a service-account JSON path, an
/// empty field means Application Default Credentials.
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
