use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::plan::{ExplainPlanFormat, ExplainVariant};
use tablepro_core::{
    ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities, DriverError, TlsCapabilities,
    UnsupportedFeature,
};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::capabilities::{CAPABILITIES, KINGBASE_CAPABILITIES};
use crate::connection::PgConnection;
use crate::errors::map_pool_error;
use crate::physical::{PgEndpoint, server_info};
use crate::pool::build_pool;

/// PostgreSQL over tokio-postgres, reached through whatever transport the
/// target carries.
#[derive(Debug, Default, Clone, Copy)]
pub struct PgDriver;

/// KingbaseES, which speaks the PostgreSQL protocol and reads the same
/// catalog. It is a saved connection type of its own because it ships on
/// another port and a person picks it by name; the server tells itself
/// apart from PostgreSQL at connect (`ServerProduct`).
#[derive(Debug, Default, Clone, Copy)]
pub struct KingbaseDriver;

pub(crate) const COCKROACH_EXPLAIN_VARIANTS: &[ExplainVariant] = &[
    ExplainVariant::prefix("explain", "EXPLAIN", "EXPLAIN", ExplainPlanFormat::COCKROACH_TEXT),
    ExplainVariant::prefix(
        "analyze",
        "EXPLAIN ANALYZE",
        "EXPLAIN ANALYZE",
        ExplainPlanFormat::COCKROACH_TEXT,
    ),
];

pub(crate) const POSTGRES_EXPLAIN_VARIANTS: &[ExplainVariant] = &[
    ExplainVariant::prefix(
        "explain",
        "EXPLAIN",
        "EXPLAIN (FORMAT JSON)",
        ExplainPlanFormat::POSTGRES_JSON,
    ),
    ExplainVariant::prefix(
        "analyze",
        "EXPLAIN ANALYZE",
        "EXPLAIN (ANALYZE, FORMAT JSON)",
        ExplainPlanFormat::POSTGRES_JSON,
    ),
];

/// Open a pool to a PostgreSQL-protocol server, validating the TLS the
/// caller's engine offers. `server_info` names the product that answered.
async fn connect_pg(
    capabilities: &'static DriverCapabilities,
    options: ConnectOptions,
    cancel: CancellationToken,
) -> Result<Arc<dyn Connection>, DriverError> {
    let ConnectTarget::Network(target) = &options.target else {
        return Err(DriverError::Unsupported {
            feature: UnsupportedFeature::DatabaseFile,
        });
    };
    let tls: Option<&TlsCapabilities> = capabilities.tls.as_ref();
    if let Some(tls) = tls {
        target.tls.validate(tls, target.transport.kind().class())?;
    }
    let (setup_target, liveness) = (target.clone(), options.liveness);
    let endpoint =
        Arc::new(tablepro_net::tls::set_up_off_runtime(move || PgEndpoint::new(&setup_target, liveness)).await?);
    let tracker = TaskTracker::new();
    let pool = build_pool(endpoint.clone(), tracker.clone())?;
    // The first pool member is opened here, so a connect fails with
    // the reason the server gave and a cancel abandons the login.
    let opening = async {
        let first = pool.get().await.map_err(|error| map_pool_error(&error))?;
        server_info(&first).await
    };
    let opened = tokio::select! {
        () = cancel.cancelled() => Err(DriverError::Cancelled),
        opened = opening => opened,
    };
    match opened {
        Ok((server, string_escapes)) => Ok(Arc::new(PgConnection::new(
            endpoint,
            pool,
            tracker,
            options.workspace_settings,
            server,
            string_escapes,
        ))),
        Err(error) => {
            pool.close();
            tracker.close();
            Err(endpoint.explain(error).await)
        }
    }
}

#[async_trait]
impl DatabaseDriver for PgDriver {
    fn id(&self) -> &'static str {
        "postgres"
    }

    fn display_name(&self) -> &'static str {
        "PostgreSQL"
    }

    fn capabilities(&self) -> &'static DriverCapabilities {
        &CAPABILITIES
    }

    fn explain_variants(&self) -> &'static [ExplainVariant] {
        POSTGRES_EXPLAIN_VARIANTS
    }

    async fn connect(
        &self,
        options: ConnectOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn Connection>, DriverError> {
        connect_pg(&CAPABILITIES, options, cancel).await
    }
}

#[async_trait]
impl DatabaseDriver for KingbaseDriver {
    fn id(&self) -> &'static str {
        "kingbasees"
    }

    fn display_name(&self) -> &'static str {
        "KingbaseES"
    }

    fn capabilities(&self) -> &'static DriverCapabilities {
        &KINGBASE_CAPABILITIES
    }

    fn explain_variants(&self) -> &'static [ExplainVariant] {
        POSTGRES_EXPLAIN_VARIANTS
    }

    async fn connect(
        &self,
        options: ConnectOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn Connection>, DriverError> {
        connect_pg(&KINGBASE_CAPABILITIES, options, cancel).await
    }
}
