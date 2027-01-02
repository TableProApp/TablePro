use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::plan::{ExplainPlanFormat, ExplainVariant};
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::R2SqlConnection;
use crate::endpoint::R2SqlEndpoint;

/// Cloudflare R2 SQL over its HTTPS query API, reached through whatever
/// transport the target carries.
#[derive(Debug, Default, Clone, Copy)]
pub struct CloudflareR2SqlDriver;

#[async_trait]
impl DatabaseDriver for CloudflareR2SqlDriver {
    fn id(&self) -> &'static str {
        "cloudflarer2sql"
    }

    fn display_name(&self) -> &'static str {
        "Cloudflare R2 SQL"
    }

    fn capabilities(&self) -> &'static DriverCapabilities {
        &CAPABILITIES
    }

    fn explain_variants(&self) -> &'static [ExplainVariant] {
        // EXPLAIN returns a text plan; PLAIN_TEXT is shown as text, not parsed,
        // so an unexpected shape still displays.
        const VARIANTS: &[ExplainVariant] = &[ExplainVariant::prefix(
            "explain",
            "Explain",
            "EXPLAIN",
            ExplainPlanFormat::PLAIN_TEXT,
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
        let endpoint = R2SqlEndpoint::new(target, options.liveness, &options.environment)?;
        // The API has no login of its own, so the first request proves the
        // token and the handshake; a cancel abandons it.
        tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            identified = endpoint.identify() => identified?,
        };
        Ok(Arc::new(R2SqlConnection::new(endpoint, options.workspace_settings)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_driver_names_itself() {
        assert_eq!(CloudflareR2SqlDriver.id(), "cloudflarer2sql");
        assert_eq!(CloudflareR2SqlDriver.display_name(), "Cloudflare R2 SQL");
        assert_eq!(CloudflareR2SqlDriver.capabilities().default_port(), Some(443));
    }

    #[test]
    fn the_only_explain_variant_prepends_explain_and_shows_raw_text() {
        let variants = CloudflareR2SqlDriver.explain_variants();

        assert_eq!(variants.len(), 1);
        assert_eq!(variants[0].sent_text("SELECT 1"), "EXPLAIN SELECT 1");
        assert_eq!(variants[0].format.as_str(), ExplainPlanFormat::PLAIN_TEXT.as_str());
    }
}
