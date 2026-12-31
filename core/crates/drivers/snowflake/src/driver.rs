use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, EngineCategory,
    UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::SnowflakeConnection;
use crate::endpoint::SnowflakeEndpoint;

/// Snowflake over its SQL REST API, reached through whatever transport
/// the target carries.
#[derive(Debug, Default, Clone, Copy)]
pub struct SnowflakeDriver;

#[async_trait]
impl DatabaseDriver for SnowflakeDriver {
    fn id(&self) -> &'static str {
        "snowflake"
    }

    fn display_name(&self) -> &'static str {
        "Snowflake"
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
        let endpoint = SnowflakeEndpoint::new(target, options.liveness, &options.environment)?;
        // The REST API has no login handshake, so the first request is the
        // one that proves the token, and a cancel abandons it.
        let server = tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            identified = endpoint.identify() => identified?,
        };
        Ok(Arc::new(SnowflakeConnection::new(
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
        assert_eq!(SnowflakeDriver.id(), "snowflake");
        assert_eq!(SnowflakeDriver.display_name(), "Snowflake");
        assert_eq!(SnowflakeDriver.capabilities().default_port(), Some(443));
        assert_eq!(SnowflakeDriver.category(), EngineCategory::Analytical);
    }
}
