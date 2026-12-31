use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::SurrealConnection;
use crate::endpoint::SurrealEndpoint;

/// SurrealDB over its HTTP JSON-RPC endpoint.
#[derive(Debug, Default, Clone, Copy)]
pub struct SurrealDriver;

#[async_trait]
impl DatabaseDriver for SurrealDriver {
    fn id(&self) -> &'static str {
        "surrealdb"
    }

    fn display_name(&self) -> &'static str {
        "SurrealDB"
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
        let endpoint = SurrealEndpoint::new(target, options.liveness, &options.environment)?;
        // HTTP has no login of its own, so the first request proves the
        // password and the scope, and a cancel abandons it.
        let server = tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            identified = endpoint.identify() => identified?,
        };
        Ok(Arc::new(SurrealConnection::new(
            endpoint,
            options.workspace_settings,
            server,
        )))
    }
}
