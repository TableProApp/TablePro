use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, EngineCategory,
    UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::InfluxConnection;
use crate::endpoint::InfluxEndpoint;

/// An InfluxDB server, reached over the HTTP `/query` API through whatever
/// transport the target carries.
#[derive(Debug, Default, Clone, Copy)]
pub struct InfluxDriver;

#[async_trait]
impl DatabaseDriver for InfluxDriver {
    fn id(&self) -> &'static str {
        "influxdb"
    }

    fn display_name(&self) -> &'static str {
        "InfluxDB"
    }

    fn capabilities(&self) -> &'static DriverCapabilities {
        &CAPABILITIES
    }

    // A timeseries engine sits with the analytical stores in the dialog.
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
        let endpoint = InfluxEndpoint::new(target, options.liveness, &options.environment)?;
        // HTTP has no login of its own, so the first request is the one
        // that proves the token, and a cancel abandons it.
        let server = tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            identified = endpoint.identify() => identified?,
        };
        Ok(Arc::new(InfluxConnection::new(
            endpoint,
            options.workspace_settings,
            server,
        )))
    }
}
