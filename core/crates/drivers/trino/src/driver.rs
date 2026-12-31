use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, EngineCategory,
    UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::TrinoConnection;
use crate::endpoint::TrinoEndpoint;

/// Trino over its HTTP client protocol, reached through whatever
/// transport the target carries.
#[derive(Debug, Default, Clone, Copy)]
pub struct TrinoDriver;

#[async_trait]
impl DatabaseDriver for TrinoDriver {
    fn id(&self) -> &'static str {
        "trino"
    }

    fn display_name(&self) -> &'static str {
        "Trino"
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
        let endpoint = TrinoEndpoint::new(target, options.liveness, &options.environment)?;
        // HTTP has no login of its own, so the first query is the one that
        // proves the credentials, and a cancel abandons it.
        let server = tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            identified = endpoint.identify() => identified?,
        };
        Ok(Arc::new(TrinoConnection::new(
            Arc::new(endpoint),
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
        assert_eq!(TrinoDriver.id(), "trino");
        assert_eq!(TrinoDriver.display_name(), "Trino");
        assert_eq!(TrinoDriver.capabilities().default_port(), Some(8080));
    }
}
