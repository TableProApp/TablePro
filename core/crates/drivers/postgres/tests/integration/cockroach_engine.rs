//! The connection and DDL conformance suites against CockroachDB, which
//! the PostgreSQL driver reaches over the same protocol.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, DatabaseDriver, LivenessPolicy, NetworkEndpoint, TableRef, TlsConfig, WorkspaceSettings,
};
use tablepro_driver_postgres::{PgDriver, WORKSPACE_POOL_MAX_SIZE};
use tablepro_test_fixtures::CockroachFixture;
use tablepro_test_support::FaultTransport;
use tablepro_test_support::conformance::{
    ConformanceDdlEngine, ConformanceEngine, ConformanceFailure, EditorTransactionEngine, NetworkConformanceEngine,
    PooledConformanceEngine, StatementListEngine,
};

use crate::support::{direct, options_over, password};

pub struct CockroachEngine {
    fixture: CockroachFixture,
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

#[async_trait]
impl ConformanceEngine for CockroachEngine {
    fn driver() -> Arc<dyn DatabaseDriver> {
        Arc::new(PgDriver)
    }

    async fn start() -> Result<Self, ConformanceFailure> {
        let fixture = CockroachFixture::start().await.map_err(ConformanceFailure::setup)?;
        Ok(Self { fixture })
    }

    fn connect_options(&self, settings: WorkspaceSettings, liveness: LivenessPolicy) -> ConnectOptions {
        options_over(
            direct(self.fixture.host(), self.fixture.port(), &liveness),
            password(&self.fixture.password_credentials()),
            self.fixture.database(),
            TlsConfig::disabled(),
            settings,
            liveness,
        )
    }

    fn scratch_table(&self, name: &str) -> TableRef {
        TableRef::new(Some("public".to_owned()), name)
    }

    fn create_scratch_table_sql(&self, table: &TableRef) -> String {
        format!(
            "CREATE TABLE public.{} (id integer PRIMARY KEY, label text NOT NULL)",
            quoted(&table.name)
        )
    }

    fn unbounded_statement_sql(&self, marker: &str) -> String {
        format!("SELECT /* {marker} */ pg_sleep(3600), '{marker}'")
    }

    async fn blocking_statement_sql(&self, marker: &str, hold: Duration) -> Result<String, ConformanceFailure> {
        Ok(format!("SELECT pg_sleep({}) /* {marker} */", hold.as_secs_f64()))
    }

    fn row_source_sql(&self, rows: u64) -> String {
        format!("SELECT generate_series(1, {rows})")
    }
}

#[async_trait]
impl NetworkConformanceEngine for CockroachEngine {
    async fn faulty_connect_options(
        &self,
        settings: WorkspaceSettings,
        liveness: LivenessPolicy,
    ) -> Result<(ConnectOptions, Arc<FaultTransport>), ConformanceFailure> {
        let endpoint =
            NetworkEndpoint::new(self.fixture.host(), self.fixture.port()).map_err(ConformanceFailure::setup)?;
        let fault = Arc::new(FaultTransport::direct(endpoint, &liveness).map_err(ConformanceFailure::setup)?);
        let options = options_over(
            fault.clone(),
            password(&self.fixture.password_credentials()),
            self.fixture.database(),
            TlsConfig::disabled(),
            settings,
            liveness,
        );
        Ok((options, fault))
    }
}

impl StatementListEngine for CockroachEngine {
    /// `pg_stat_activity` is empty here. The server's own list drops
    /// comments, so the marker is also a value the statement returns.
    fn running_statement_count_sql(&self, marker: &str) -> String {
        format!(
            "SELECT count(*) FROM [SHOW CLUSTER STATEMENTS] \
             WHERE query LIKE '%{marker}%' AND query NOT LIKE '%SHOW CLUSTER STATEMENTS%'"
        )
    }
}

impl PooledConformanceEngine for CockroachEngine {
    const WORKSPACE_POOL_MAX_SIZE: usize = WORKSPACE_POOL_MAX_SIZE;
}

impl EditorTransactionEngine for CockroachEngine {
    fn begin_sql(&self) -> String {
        "BEGIN".to_owned()
    }

    fn commit_sql(&self) -> String {
        "COMMIT".to_owned()
    }
}

impl ConformanceDdlEngine for CockroachEngine {
    fn integer_type(&self) -> &'static str {
        "integer"
    }

    fn text_type(&self) -> &'static str {
        "text"
    }

    fn timestamp_type(&self) -> &'static str {
        "timestamp"
    }

    fn current_timestamp_expression(&self) -> &'static str {
        "CURRENT_TIMESTAMP"
    }
}

mod suite {
    use super::CockroachEngine;

    tablepro_test_support::connection_conformance_suite! {
        engine: CockroachEngine,
        docker: true,
        endpoint: network,
        server_stop: true,
        pool: pooled,
        editor_transactions: true,
        unsupported_types: false,
        bounded_ddl: false,
    }

    tablepro_test_support::ddl_conformance_suite! {
        engine: CockroachEngine,
        docker: true,
    }
}
