use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::KafkaConnection;
use crate::endpoint::KafkaEndpoint;

/// Apache Kafka, and servers that speak its protocol, over rskafka,
/// reached through whatever transport the target carries.
#[derive(Debug, Default, Clone, Copy)]
pub struct KafkaDriver;

#[async_trait]
impl DatabaseDriver for KafkaDriver {
    fn id(&self) -> &'static str {
        "kafka"
    }

    fn display_name(&self) -> &'static str {
        "Apache Kafka"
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
        let (setup_target, liveness, environment) = (target.clone(), options.liveness, options.environment.clone());
        let endpoint = Arc::new(
            tablepro_net::tls::set_up_off_runtime(move || KafkaEndpoint::new(&setup_target, liveness, &environment))
                .await?,
        );
        // The first client opens here, so a refused login or a failed
        // handshake is the connect's error and a cancel abandons the login.
        let opened = tokio::select! {
            () = cancel.cancelled() => Err(DriverError::Cancelled),
            opened = endpoint.open() => opened,
        };
        let client = opened?;
        Ok(Arc::new(KafkaConnection::new(
            endpoint,
            client,
            options.workspace_settings,
        )))
    }
}
