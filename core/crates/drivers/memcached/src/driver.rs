use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::MemcachedConnection;
use crate::endpoint::MemcachedEndpoint;

/// Memcached over its text protocol, reached through whatever transport
/// the target carries.
#[derive(Debug, Default, Clone, Copy)]
pub struct MemcachedDriver;

#[async_trait]
impl DatabaseDriver for MemcachedDriver {
    fn id(&self) -> &'static str {
        "memcached"
    }

    fn display_name(&self) -> &'static str {
        "Memcached"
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
        let (setup_target, liveness, environment) = (target.clone(), options.liveness, options.environment.clone());
        let endpoint = Arc::new(
            tablepro_net::tls::set_up_off_runtime(move || {
                MemcachedEndpoint::new(&setup_target, liveness, &environment)
            })
            .await?,
        );
        // The first link opens here, so a refused login or a failed
        // handshake is the connect's error and a cancel abandons it.
        let opening = async {
            let mut first = endpoint.open().await?;
            let server = endpoint.server_info(&mut first).await?;
            Ok::<_, DriverError>((first, server))
        };
        let opened = tokio::select! {
            () = cancel.cancelled() => Err(DriverError::Cancelled),
            opened = opening => opened,
        };
        let (first, server) = match opened {
            Ok(opened) => opened,
            Err(error) => return Err(endpoint.explain(error).await),
        };
        Ok(Arc::new(MemcachedConnection::new(
            endpoint,
            first,
            options.workspace_settings,
            server,
        )))
    }
}
