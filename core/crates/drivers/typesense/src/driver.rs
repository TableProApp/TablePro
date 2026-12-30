use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::TypesenseConnection;
use crate::endpoint::TypesenseEndpoint;

/// Typesense, over its HTTP REST API, reached through whatever transport
/// the target carries.
#[derive(Debug, Default, Clone, Copy)]
pub struct TypesenseDriver;

#[async_trait]
impl DatabaseDriver for TypesenseDriver {
    fn id(&self) -> &'static str {
        "typesense"
    }

    fn display_name(&self) -> &'static str {
        "Typesense"
    }

    fn capabilities(&self) -> &'static DriverCapabilities {
        &CAPABILITIES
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
        target
            .options
            .validate(&CAPABILITIES, target.transport.kind().class())?;
        let endpoint = Arc::new(TypesenseEndpoint::new(
            target,
            options.liveness,
            &options.environment,
        )?);
        // The login's first request runs here, so a refused key or a
        // failed handshake is the connect's error and a cancel abandons
        // the login.
        let server = tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            identified = endpoint.identify() => match identified {
                Ok(server) => server,
                Err(error) => return Err(endpoint.explain(error).await),
            },
        };
        Ok(Arc::new(TypesenseConnection::new(
            endpoint,
            options.workspace_settings,
            server,
        )))
    }
}
