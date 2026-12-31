use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, EngineCategory,
    UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::QdrantConnection;
use crate::endpoint::QdrantEndpoint;

/// Qdrant over its REST interface, reached through whatever transport the
/// target carries.
#[derive(Debug, Default, Clone, Copy)]
pub struct QdrantDriver;

#[async_trait]
impl DatabaseDriver for QdrantDriver {
    fn id(&self) -> &'static str {
        "qdrant"
    }

    fn display_name(&self) -> &'static str {
        "Qdrant"
    }

    fn capabilities(&self) -> &'static DriverCapabilities {
        &CAPABILITIES
    }

    fn category(&self) -> EngineCategory {
        EngineCategory::Document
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
        let endpoint = QdrantEndpoint::new(target, options.liveness, &options.environment)?;
        // REST has no login of its own, so the first request proves the
        // API key, and a cancel abandons it.
        let server = tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            identified = endpoint.identify() => identified?,
        };
        let endpoint = Arc::new(endpoint);
        Ok(Arc::new(QdrantConnection::new(
            endpoint,
            options.workspace_settings,
            server,
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_names_itself() {
        assert_eq!(QdrantDriver.id(), "qdrant");
        assert_eq!(QdrantDriver.display_name(), "Qdrant");
        assert_eq!(QdrantDriver.capabilities().default_port(), Some(6333));
        assert_eq!(QdrantDriver.category(), EngineCategory::Document);
    }
}
