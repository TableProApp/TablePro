use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    ConnectOptions, DatabaseDriver, LivenessPolicy, NetworkEndpoint, TableRef, TlsConfig, WorkspaceSettings,
};
use tablepro_driver_oracle::{OracleDriver, WORKSPACE_POOL_MAX_SIZE};
use tablepro_test_fixtures::OracleFixture;
use tablepro_test_support::FaultTransport;
use tablepro_test_support::conformance::{
    BoundedDdlEngine, ConformanceDdlEngine, ConformanceEngine, ConformanceFailure, EditorTransactionEngine,
    LargeTableEngine, NetworkConformanceEngine, PooledConformanceEngine, StatementListEngine, TypedConformanceEngine,
    UnsupportedTypeCase,
};

use crate::support::{OWNER, direct, fixture_options_as, options_over, owned, password, quoted};

pub struct OracleEngine {
    fixture: OracleFixture,
}

impl OracleEngine {
    pub fn has_json(&self) -> bool {
        self.fixture.version().major() >= 21
    }

    pub fn has_booleans(&self) -> bool {
        self.fixture.version().major() >= 23
    }

    // 12.1 brought identity columns, and defaults that ask a sequence.
    pub fn has_identities(&self) -> bool {
        self.fixture.version().major() >= 12
    }

    // The free 11.2 has none.
    pub fn has_partitions(&self) -> bool {
        self.fixture.version().major() >= 12
    }

    pub fn indents_xml(&self) -> bool {
        self.fixture.version().major() == 21
    }

    pub fn admin_options(&self) -> ConnectOptions {
        fixture_options_as(
            &self.fixture,
            &self.fixture.admin_credentials(),
            WorkspaceSettings::workspace(false),
        )
    }
}

fn sql_name(table: &TableRef) -> String {
    format!("{OWNER}.{}", quoted(&table.name))
}

#[async_trait]
impl ConformanceEngine for OracleEngine {
    fn driver() -> Arc<dyn DatabaseDriver> {
        Arc::new(OracleDriver)
    }

    async fn start() -> Result<Self, ConformanceFailure> {
        let fixture = OracleFixture::start().await.map_err(ConformanceFailure::setup)?;
        Ok(Self { fixture })
    }

    fn connect_options(&self, settings: WorkspaceSettings, liveness: LivenessPolicy) -> ConnectOptions {
        options_over(
            direct(self.fixture.host(), self.fixture.port(), &liveness),
            password(&self.fixture.password_credentials()),
            self.fixture.service(),
            TlsConfig::disabled(),
            settings,
            liveness,
        )
    }

    fn scratch_table(&self, name: &str) -> TableRef {
        owned(name)
    }

    fn create_scratch_table_sql(&self, table: &TableRef) -> String {
        format!(
            "CREATE TABLE {} (\"id\" NUMBER(10) PRIMARY KEY, \"label\" VARCHAR2(200) NOT NULL)",
            sql_name(table)
        )
    }

    fn unbounded_statement_sql(&self, marker: &str) -> String {
        format!("SELECT /* {marker} */ work_for(86399) FROM dual")
    }

    async fn blocking_statement_sql(&self, marker: &str, hold: Duration) -> Result<String, ConformanceFailure> {
        Ok(format!(
            "SELECT /* {marker} */ work_for({}) AS done FROM dual",
            hold.as_secs_f64()
        ))
    }

    fn row_source_sql(&self, rows: u64) -> String {
        format!(
            "SELECT ROWNUM AS n FROM (SELECT 1 FROM dual CONNECT BY LEVEL <= 1000) a, \
             (SELECT 1 FROM dual CONNECT BY LEVEL <= {}) b WHERE ROWNUM <= {rows}",
            rows.div_ceil(1000)
        )
    }

    fn snippet_sql(&self, written: String) -> String {
        match self.has_identities() {
            true => written,
            false => written.replace("GENERATED ALWAYS AS IDENTITY", "DEFAULT 1"),
        }
    }

    fn trivial_read_sql(&self) -> String {
        "SELECT 1 FROM dual".to_owned()
    }
}

#[async_trait]
impl NetworkConformanceEngine for OracleEngine {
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
            self.fixture.service(),
            TlsConfig::disabled(),
            settings,
            liveness,
        );
        Ok((options, fault))
    }
}

impl StatementListEngine for OracleEngine {
    fn running_statement_count_sql(&self, marker: &str) -> String {
        format!(
            "SELECT CAST(COUNT(*) AS NUMBER(9)) FROM v$session s JOIN v$sql q ON q.sql_id = s.sql_id AND q.child_number = s.sql_child_number \
             WHERE s.status = 'ACTIVE' AND q.sql_text LIKE '%{marker}%' AND s.sid <> SYS_CONTEXT('USERENV', 'SID')"
        )
    }
}

impl PooledConformanceEngine for OracleEngine {
    const WORKSPACE_POOL_MAX_SIZE: usize = WORKSPACE_POOL_MAX_SIZE;
}

impl EditorTransactionEngine for OracleEngine {
    fn begin_sql(&self) -> String {
        "SET TRANSACTION READ WRITE".to_owned()
    }

    fn commit_sql(&self) -> String {
        "COMMIT".to_owned()
    }
}

impl TypedConformanceEngine for OracleEngine {
    fn unsupported_type_cases(&self) -> Vec<UnsupportedTypeCase> {
        let case = |setup: &[&str], declaration: &str, value: &str| UnsupportedTypeCase {
            setup_sql: setup.iter().map(|sql| (*sql).to_owned()).collect(),
            declaration: declaration.to_owned(),
            insert_value_sql: value.to_owned(),
        };
        vec![
            case(
                &["CREATE TYPE point_t AS OBJECT (x NUMBER, y NUMBER)"],
                "\"v\" point_t",
                "point_t(1, 2)",
            ),
            case(
                &["CREATE TYPE tags_t AS VARRAY(3) OF VARCHAR2(10)"],
                "\"v\" tags_t",
                "tags_t('a', 'b')",
            ),
            case(&[], "\"v\" BFILE", "BFILENAME('NO_SUCH_DIR', 'a.bin')"),
            case(&[], "\"v\" XMLTYPE", "XMLTYPE('<a>1</a>')"),
        ]
    }
}

impl BoundedDdlEngine for OracleEngine {
    fn schema_change_exceeding_sql(&self, table: &TableRef, duration: Duration) -> String {
        format!(
            "DECLARE done NUMBER; BEGIN done := work_for({}); EXECUTE IMMEDIATE 'CREATE TABLE {} (id NUMBER)'; END;",
            duration.as_secs_f64(),
            sql_name(table)
        )
    }
}

impl ConformanceDdlEngine for OracleEngine {
    fn integer_type(&self) -> &'static str {
        "NUMBER(10)"
    }

    fn text_type(&self) -> &'static str {
        "VARCHAR2(255)"
    }

    fn timestamp_type(&self) -> &'static str {
        "TIMESTAMP(6)"
    }

    fn current_timestamp_expression(&self) -> &'static str {
        "SYSTIMESTAMP"
    }
}

impl LargeTableEngine for OracleEngine {
    fn fill_scratch_table_sql(&self, table: &TableRef, rows: u64, label_width: usize) -> Vec<String> {
        vec![format!(
            "INSERT INTO {} (\"id\", \"label\") SELECT n, LPAD(n, {label_width}, '0') FROM ({})",
            sql_name(table),
            self.row_source_sql(rows)
        )]
    }
}

mod suite {
    use super::OracleEngine;

    tablepro_test_support::connection_conformance_suite! {
        engine: OracleEngine,
        docker: true,
        endpoint: network,
        server_stop: true,
        pool: pooled,
        editor_transactions: true,
        unsupported_types: true,
        bounded_ddl: true,
    }

    tablepro_test_support::ddl_conformance_suite! {
        engine: OracleEngine,
        docker: true,
    }

    tablepro_test_support::large_table_conformance_suite! {
        engine: OracleEngine,
        docker: true,
    }
}
