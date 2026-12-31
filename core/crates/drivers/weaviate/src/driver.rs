use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::WeaviateConnection;
use crate::endpoint::WeaviateEndpoint;

/// A Weaviate cluster, over its REST and GraphQL API.
#[derive(Debug, Default, Clone, Copy)]
pub struct WeaviateDriver;

#[async_trait]
impl DatabaseDriver for WeaviateDriver {
    fn id(&self) -> &'static str {
        "weaviate"
    }

    fn display_name(&self) -> &'static str {
        "Weaviate"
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
        let endpoint = WeaviateEndpoint::new(target, options.liveness, &options.environment)?;
        // HTTP carries no login of its own, so the first request to
        // `/v1/meta` is where a refused key or a failed handshake shows
        // up, and a cancel abandons it.
        let server = tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            identified = endpoint.identify() => identified?,
        };
        Ok(Arc::new(WeaviateConnection::new(
            endpoint,
            options.workspace_settings,
            server,
        )))
    }
}
