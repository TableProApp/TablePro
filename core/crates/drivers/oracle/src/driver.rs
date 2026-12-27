use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::plan::ExplainVariant;
use tablepro_core::{
    ConfigError, ConnectOptions, ConnectTarget, Connection, ConnectionWarning, DatabaseDriver, DriverCapabilities,
    DriverError, UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::OracleConnection;
use crate::endpoint::OracleEndpoint;
use crate::errors::map_pool_error;
use crate::pool::{OraclePool, build_pool};
use crate::server::Server;
use crate::tls_modes::settle;

#[derive(Debug, Default, Clone, Copy)]
pub struct OracleDriver;

#[async_trait]
impl DatabaseDriver for OracleDriver {
    fn id(&self) -> &'static str {
        "oracle"
    }

    fn display_name(&self) -> &'static str {
        "Oracle"
    }

    fn capabilities(&self) -> &'static DriverCapabilities {
        &CAPABILITIES
    }

    fn explain_variants(&self) -> &'static [ExplainVariant] {
        crate::explain::VARIANTS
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
        let mut setup_target = target.clone();
        let mut warnings = Vec::new();
        if let Some(tls) = CAPABILITIES.tls.as_ref() {
            let (settled, warning) = settle(&target.tls, tls, target.transport.kind().class())?;
            setup_target.tls = settled;
            warnings.extend(warning);
        }
        if !CAPABILITIES.supports(target.credentials.mode()) {
            return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
        }
        let (liveness, settings) = (options.liveness, options.workspace_settings);
        let environment = options.environment.clone();
        let endpoint = Arc::new(
            tablepro_net::tls::set_up_off_runtime(move || {
                OracleEndpoint::new(&setup_target, liveness, &settings, &environment)
            })
            .await?,
        );
        let pool = build_pool(endpoint.clone())?;
        // The first pool member is opened here, so a connect fails with the server's own reason.
        let opened = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(DriverError::Cancelled),
            opened = first_member(&pool, &endpoint, &cancel) => opened,
        };
        match opened {
            Ok((server, expiry)) => {
                warnings.extend(expiry);
                let settings = options.workspace_settings;
                Ok(Arc::new(OracleConnection::new(
                    endpoint, pool, settings, server, warnings,
                )))
            }
            Err(error) => {
                pool.close();
                Err(endpoint.explain(error).await)
            }
        }
    }
}

async fn first_member(
    pool: &OraclePool,
    endpoint: &OracleEndpoint,
    cancel: &CancellationToken,
) -> Result<(Server, Option<ConnectionWarning>), DriverError> {
    let link = pool.get().await.map_err(map_pool_error)?;
    let gate = Arc::new(link.gate()?);
    let server = endpoint.within_login(cancel, link.work(gate, Server::read)).await?;
    Ok((server, link.login_warning()))
}
