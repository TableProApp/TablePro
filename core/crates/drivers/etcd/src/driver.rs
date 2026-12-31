use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::EtcdConnection;
use crate::endpoint::EtcdEndpoint;

/// etcd, over its v3 gRPC-gateway JSON API, reached through whatever
/// transport the target carries.
#[derive(Debug, Default, Clone, Copy)]
pub struct EtcdDriver;

#[async_trait]
impl DatabaseDriver for EtcdDriver {
    fn id(&self) -> &'static str {
        "etcd"
    }

    fn display_name(&self) -> &'static str {
        "etcd"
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
        let endpoint = EtcdEndpoint::new(target, options.liveness, &options.environment)?;
        // HTTP has no login of its own, so the first request is the one
        // that signs in and reads the version, and a cancel abandons it.
        let server = tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            identified = endpoint.identify() => identified?,
        };
        Ok(Arc::new(EtcdConnection::new(
            endpoint,
            options.workspace_settings,
            server,
        )))
    }
}
