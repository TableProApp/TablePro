use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::Neo4jConnection;
use crate::endpoint::Neo4jEndpoint;

/// Neo4j, over neo4rs on Bolt, reached through whatever transport the
/// target carries.
///
/// The connect dialog should list Neo4j under a graph family. The default
/// `category()` returns the one that follows the data model; it stays that
/// way until the core has `EngineCategory::Graph`.
#[derive(Debug, Default, Clone, Copy)]
pub struct Neo4jDriver;

#[async_trait]
impl DatabaseDriver for Neo4jDriver {
    fn id(&self) -> &'static str {
        "neo4j"
    }

    fn display_name(&self) -> &'static str {
        "Neo4j"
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

        // The Bolt handshake opens here, so a refused password or a failed
        // handshake is the connect's error and a cancel abandons the login.
        let setup_target = target.clone();
        let (liveness, environment) = (options.liveness, options.environment.clone());
        let opening = async {
            let endpoint = Arc::new(Neo4jEndpoint::connect(&setup_target, liveness, &environment).await?);
            let server = endpoint.server_info().await?;
            Ok::<_, DriverError>((endpoint, server))
        };
        let (endpoint, server) = tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            opened = opening => opened?,
        };
        Ok(Arc::new(Neo4jConnection::new(
            endpoint,
            options.workspace_settings,
            server,
        )))
    }
}
