//! The connection conformance suite against a libSQL server.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, DatabaseDriver, EditorSession, LivenessPolicy, NetworkEndpoint, TableRef, TlsConfig,
    WorkspaceSettings,
};
use tablepro_driver_libsql::LibsqlDriver;
use tablepro_test_fixtures::LibsqlFixture;
use tablepro_test_support::FaultTransport;
use tablepro_test_support::conformance::{
    ConformanceDdlEngine, ConformanceEngine, ConformanceFailure, EditorTransactionEngine, LargeTableEngine,
    NetworkConformanceEngine, ServerStopEngine,
};

use crate::support::{direct, options_over, quoted, token};

pub struct LibsqlEngine {
    fixture: LibsqlFixture,
}

#[async_trait]
impl ConformanceEngine for LibsqlEngine {
    fn driver() -> Arc<dyn DatabaseDriver> {
        Arc::new(LibsqlDriver)
    }

    async fn start() -> Result<Self, ConformanceFailure> {
        let fixture = LibsqlFixture::start().await.map_err(ConformanceFailure::setup)?;
        Ok(Self { fixture })
    }

    fn connect_options(&self, settings: WorkspaceSettings, liveness: LivenessPolicy) -> ConnectOptions {
        options_over(
            direct(self.fixture.host(), self.fixture.port(), &liveness),
            token(self.fixture.token()),
            TlsConfig::disabled(),
            settings,
            liveness,
        )
    }

    fn scratch_table(&self, name: &str) -> TableRef {
        TableRef::unqualified(name)
    }

    fn create_scratch_table_sql(&self, table: &TableRef) -> String {
        format!(
            "CREATE TABLE {} (id integer primary key, label text not null)",
            quoted(&table.name)
        )
    }

    fn unbounded_statement_sql(&self, marker: &str) -> String {
        format!("WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT count(*), '{marker}' FROM r")
    }

    /// SQLite has no sleep, so the read counts for longer than `hold`
    /// takes on any machine the suite runs on: some ten million rows a
    /// second on a fast one.
    async fn blocking_statement_sql(&self, marker: &str, hold: Duration) -> Result<String, ConformanceFailure> {
        let rows = hold.as_secs() * 20_000_000;
        Ok(format!(
            "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < {rows}) \
             SELECT count(*), '{marker}' FROM r"
        ))
    }

    fn row_source_sql(&self, rows: u64) -> String {
        format!("WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < {rows}) SELECT n FROM r")
    }
}

#[async_trait]
impl NetworkConformanceEngine for LibsqlEngine {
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
            token(self.fixture.token()),
            TlsConfig::disabled(),
            settings,
            liveness,
        );
        Ok((options, fault))
    }
}

/// The server lists no statements. Each case has it to itself, so its
/// processor time says whether the case's one is still running.
#[async_trait]
impl ServerStopEngine for LibsqlEngine {
    async fn running_statements(&self, _monitor: &dyn EditorSession, _marker: &str) -> Result<u64, ConformanceFailure> {
        self.fixture
            .is_busy()
            .await
            .map(u64::from)
            .map_err(ConformanceFailure::setup)
    }
}

impl EditorTransactionEngine for LibsqlEngine {
    fn begin_sql(&self) -> String {
        "BEGIN".to_owned()
    }

    fn commit_sql(&self) -> String {
        "COMMIT".to_owned()
    }
}

impl ConformanceDdlEngine for LibsqlEngine {
    fn integer_type(&self) -> &'static str {
        "INTEGER"
    }

    fn text_type(&self) -> &'static str {
        "TEXT"
    }

    fn timestamp_type(&self) -> &'static str {
        "TEXT"
    }

    fn current_timestamp_expression(&self) -> &'static str {
        "CURRENT_TIMESTAMP"
    }
}

impl LargeTableEngine for LibsqlEngine {
    fn fill_scratch_table_sql(&self, table: &TableRef, rows: u64, label_width: usize) -> Vec<String> {
        vec![format!(
            "WITH RECURSIVE numbers(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM numbers WHERE n < {rows}) \
             INSERT INTO {} (id, label) SELECT n, printf('%0{label_width}d', n) FROM numbers",
            quoted(&table.name)
        )]
    }
}

mod suite {
    use super::LibsqlEngine;

    tablepro_test_support::connection_conformance_suite! {
        engine: LibsqlEngine,
        docker: true,
        endpoint: network,
        server_stop: true,
        pool: unbounded,
        editor_transactions: true,
        unsupported_types: false,
        bounded_ddl: false,
    }

    tablepro_test_support::ddl_conformance_suite! {
        engine: LibsqlEngine,
        docker: true,
    }

    tablepro_test_support::large_table_conformance_suite! {
        engine: LibsqlEngine,
        docker: true,
    }
}
