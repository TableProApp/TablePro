//! What the SurrealDB integration modules share: a connection over the
//! fixture's port, and one-line reads and writes through the driver.
//!
//! The connection's database name is the SurrealDB namespace
//! (`endpoint::SurrealEndpoint::new`), so `NS` is the namespace and `DB`
//! the database the tests define inside it. A raw read runs on the base
//! scope, which carries no database, so reads prefix `USE`; `write_batch`
//! takes the database from the table's schema, so writes do not.

use std::sync::Arc;
use std::time::Duration;

use secrecy::SecretString;
use tablepro_core::statement::{GuardedStatement, Statement, StatementBuilder};
use tablepro_core::{
    CallOptions, ConnectEnvironment, ConnectOptions, ConnectTarget, Connection, Credentials, DatabaseDriver,
    ForeignKeyMode, LivenessPolicy, NetworkEndpoint, NetworkTarget, QueryResult, RowLimit, TableRef, TlsConfig,
    Transport, Value, WorkspaceSettings, WriteBatch, WriteKind,
};
use tablepro_driver_surrealdb::SurrealDriver;
use tablepro_net::DirectTcpTransport;
use tablepro_test_fixtures::{FixtureCredentials, SurrealdbFixture};
use tablepro_test_support::conformance::test_liveness;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub const CALL: Duration = Duration::from_secs(30);
/// The connection's namespace.
pub const NS: &str = "tp_ns";
/// The database defined inside the namespace.
pub const DB: &str = "tp_db";

pub fn within(limit: Duration) -> CallOptions {
    CallOptions::new(Some(Instant::now() + limit), CancellationToken::new())
}

pub fn statement(sql: &str) -> Statement {
    let mut builder = StatementBuilder::new();
    builder.push_sql(sql);
    builder.finish()
}

pub fn direct(host: &str, port: u16, liveness: &LivenessPolicy) -> Arc<dyn Transport> {
    let endpoint = NetworkEndpoint::new(host, port).expect("a valid endpoint");
    Arc::new(DirectTcpTransport::new(endpoint, liveness))
}

pub fn password(credentials: &FixtureCredentials) -> Credentials {
    Credentials::Password {
        username: credentials.username.clone(),
        password: SecretString::from(credentials.password.clone()),
    }
}

pub fn fixture_options(fixture: &SurrealdbFixture, settings: WorkspaceSettings) -> ConnectOptions {
    let liveness = test_liveness();
    ConnectOptions {
        target: ConnectTarget::Network(NetworkTarget {
            transport: direct(fixture.host(), fixture.port(), &liveness),
            credentials: password(&fixture.credentials()),
            database: Some(NS.to_owned()),
            tls: TlsConfig::disabled(),
            options: Default::default(),
        }),
        workspace_settings: settings,
        liveness,
        environment: ConnectEnvironment::new("test"),
    }
}

pub async fn start() -> SurrealdbFixture {
    SurrealdbFixture::start().await.expect("a SurrealDB container")
}

pub async fn connect(fixture: &SurrealdbFixture, read_only: bool) -> Arc<dyn Connection> {
    SurrealDriver
        .connect(
            fixture_options(fixture, WorkspaceSettings::workspace(read_only)),
            CancellationToken::new(),
        )
        .await
        .expect("a connection")
}

/// Define the namespace, database and a schemaless table, then seed two
/// records. `fidelity:one` carries a big integer and a nested object whose
/// keys are not alphabetical, for the #5869 fidelity checks.
pub async fn setup(connection: &dyn Connection) {
    run_script(
        connection,
        &format!(
            "DEFINE NAMESPACE IF NOT EXISTS {NS}; \
             USE NS {NS}; \
             DEFINE DATABASE IF NOT EXISTS {DB}; \
             USE DB {DB}; \
             DEFINE TABLE fidelity SCHEMALESS; \
             CREATE fidelity:one CONTENT {{ score: 9007199254740993, doc: {{ zulu: 9007199254740993, alpha: 1, mike: 2 }} }}; \
             CREATE fidelity:two CONTENT {{ score: 1, doc: {{ only: 1 }} }};"
        ),
    )
    .await;
}

/// Run a SurrealQL script and keep the last statement's result. A failed
/// statement fails the test.
pub async fn run_script(connection: &dyn Connection, sql: &str) -> QueryResult {
    connection
        .query_bound(&statement(sql), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("a read")
}

/// A read inside the test database. `USE` selects it, since a raw read
/// carries no database of its own.
pub async fn read(connection: &dyn Connection, sql: &str) -> QueryResult {
    run_script(connection, &format!("USE NS {NS} DB {DB}; {sql}")).await
}

/// The values of a `SELECT VALUE` read, each row one cell.
pub async fn values(connection: &dyn Connection, sql: &str) -> Vec<Value> {
    read(connection, sql)
        .await
        .rows
        .into_iter()
        .map(|mut row| row.drain(..).next().expect("one value"))
        .collect()
}

#[expect(
    clippy::panic,
    reason = "a test helper: the column the test named is expected to exist"
)]
pub fn column_index(result: &QueryResult, name: &str) -> usize {
    result
        .columns
        .iter()
        .position(|column| column.name == name)
        .unwrap_or_else(|| panic!("no column {name} in {:?}", result.columns))
}

/// A row-change batch on `table` in the test database.
pub fn write_batch(table: &str, statements: &[&str]) -> WriteBatch {
    let steps = statements
        .iter()
        .map(|sql| GuardedStatement::unguarded(statement(sql)))
        .collect();
    WriteBatch::new(
        WriteKind::RowChanges,
        TableRef::new(Some(DB.to_owned()), table),
        steps,
        ForeignKeyMode::Enforced,
    )
}
