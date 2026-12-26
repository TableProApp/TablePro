use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::plan::{ExplainPlanFormat, ExplainVariant};
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;

use crate::capabilities::CAPABILITIES;
use crate::connection::LibsqlConnection;
use crate::endpoint::LibsqlEndpoint;

/// A libSQL server or a Turso database, over HTTP.
#[derive(Debug, Default, Clone, Copy)]
pub struct LibsqlDriver;

#[async_trait]
impl DatabaseDriver for LibsqlDriver {
    fn id(&self) -> &'static str {
        "libsql"
    }

    fn display_name(&self) -> &'static str {
        "libSQL"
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
        let endpoint = LibsqlEndpoint::new(target, options.liveness, &options.environment)?;
        // HTTP has no login of its own, so the first request is the one
        // that proves the token, and a cancel abandons it.
        let version = tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            identified = endpoint.identify() => identified?,
        };
        Ok(Arc::new(LibsqlConnection::new(
            endpoint,
            options.workspace_settings,
            version,
        )))
    }
}
