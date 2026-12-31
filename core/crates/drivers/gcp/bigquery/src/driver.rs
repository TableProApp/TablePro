use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use secrecy::ExposeSecret;
use tablepro_core::{
    APPLICATION_NAME, ConnectOptions, ConnectTarget, Connection, Credentials, DatabaseDriver, DriverCapabilities,
    DriverError, EngineCategory, UnsupportedFeature,
};
use tablepro_gcp_auth::TokenProvider;
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::BigQueryConnection;
use crate::errors::from_auth;
use crate::rest::BigQueryApi;

/// Google BigQuery, over its REST v2 API.
#[derive(Debug, Default, Clone, Copy)]
pub struct BigQueryDriver;

#[async_trait]
impl DatabaseDriver for BigQueryDriver {
    fn id(&self) -> &'static str {
        "bigquery"
    }

    fn display_name(&self) -> &'static str {
        "BigQuery"
    }

    fn capabilities(&self) -> &'static DriverCapabilities {
        &CAPABILITIES
    }

    fn category(&self) -> EngineCategory {
        EngineCategory::Analytical
    }

    async fn connect(
        &self,
        options: ConnectOptions,
        cancel: CancellationToken,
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
        let auth = resolve_credentials(&target.credentials, &agent)?;
        let project = target
            .database
            .clone()
            .filter(|project| !project.trim().is_empty())
            .or_else(|| auth.project_id().map(str::to_owned))
            .ok_or_else(|| DriverError::server("set the connection's database to a Google Cloud project id"))?;
        let api = Arc::new(BigQueryApi::new(auth, project, agent)?);
        // The first metadata call proves the token and the project, and a
        // cancel abandons it.
        let proving = async { api.list_datasets().await.map(|_| ()) };
        let proven = tokio::select! {
            () = cancel.cancelled() => Err(DriverError::Cancelled),
            proven = proving => proven,
        };
        proven?;
        let grace = options.liveness.cancel_grace;
        Ok(Arc::new(BigQueryConnection::new(
            api,
            options.workspace_settings,
            grace,
        )))
    }
}

/// First pass: the password field carries the path to a service-account
/// JSON file. An empty field falls back to Application Default
/// Credentials. A dedicated auth mode is a core change.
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
    if path.is_empty() {
        TokenProvider::from_adc(agent).map_err(from_auth)
    } else {
        TokenProvider::from_file(Path::new(&path), agent).map_err(from_auth)
    }
}
