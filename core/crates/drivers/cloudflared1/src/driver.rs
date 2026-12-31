use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::plan::{ExplainPlanFormat, ExplainVariant};
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::D1Connection;
use crate::endpoint::D1Endpoint;

/// A Cloudflare D1 database, over the Cloudflare REST API.
#[derive(Debug, Default, Clone, Copy)]
pub struct CloudflareD1Driver;

#[async_trait]
impl DatabaseDriver for CloudflareD1Driver {
    fn id(&self) -> &'static str {
        "cloudflared1"
    }

    fn display_name(&self) -> &'static str {
        "Cloudflare D1"
    }

    fn capabilities(&self) -> &'static DriverCapabilities {
        &CAPABILITIES
    }

    fn explain_variants(&self) -> &'static [ExplainVariant] {
        const VARIANTS: &[ExplainVariant] = &[ExplainVariant::prefix(
            "explain",
            "Explain",
            "EXPLAIN QUERY PLAN",
            ExplainPlanFormat::SQLITE_QUERY_PLAN,
        )];
        VARIANTS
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
        let endpoint = D1Endpoint::new(target, options.liveness, &options.environment)?;
        // The REST API has no login step, so the first request is the one
        // that proves the token, and a cancel abandons it.
        let version = tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            identified = endpoint.identify() => identified?,
        };
        Ok(Arc::new(D1Connection::new(
            endpoint,
            options.workspace_settings,
            version,
        )))
    }
}
