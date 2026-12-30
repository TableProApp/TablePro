use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::ElasticsearchConnection;
use crate::endpoint::ElasticsearchEndpoint;

/// Elasticsearch, and OpenSearch, over the REST API.
#[derive(Debug, Default, Clone, Copy)]
pub struct ElasticsearchDriver;

#[async_trait]
impl DatabaseDriver for ElasticsearchDriver {
    fn id(&self) -> &'static str {
        "elasticsearch"
    }

    fn display_name(&self) -> &'static str {
        "Elasticsearch"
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
        let endpoint = ElasticsearchEndpoint::new(target, options.liveness, &options.environment)?;
        // HTTP has no login of its own, so `GET /` is the request that
        // proves the key and the handshake, and a cancel abandons it.
        let server = tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            identified = endpoint.identify() => identified?,
        };
        Ok(Arc::new(ElasticsearchConnection::new(
            endpoint,
            options.workspace_settings,
            server,
        )))
    }
}
