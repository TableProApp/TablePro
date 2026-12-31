//! What the Trino integration modules share: a fixture, targets over its
//! port, and one-line connect, read and write calls.

use std::sync::Arc;
use std::time::Duration;

use secrecy::SecretString;
use tablepro_core::statement::{GuardedStatement, Statement, StatementBuilder};
use tablepro_core::{
    CallOptions, ConnectEnvironment, ConnectOptions, ConnectTarget, Connection, Credentials, DatabaseDriver,
    ForeignKeyMode, LivenessPolicy, NetworkEndpoint, NetworkTarget, RowLimit, TableRef, TlsConfig, Transport, Value,
    WorkspaceSettings, WriteBatch, WriteKind,
};
use tablepro_driver_trino::TrinoDriver;
use tablepro_net::DirectTcpTransport;
use tablepro_test_fixtures::{FixtureCredentials, TrinoFixture};
use tablepro_test_support::conformance::test_liveness;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub const CALL: Duration = Duration::from_secs(60);

pub fn within(limit: Duration) -> CallOptions {
    CallOptions::new(Some(Instant::now() + limit), CancellationToken::new())
}

pub fn statement(sql: &str) -> Statement {
    let mut builder = StatementBuilder::new();
    builder.push_sql(sql);
    builder.finish()
}

fn direct(host: &str, port: u16, liveness: &LivenessPolicy) -> Arc<dyn Transport> {
    let endpoint = NetworkEndpoint::new(host, port).expect("a valid endpoint");
    Arc::new(DirectTcpTransport::new(endpoint, liveness))
}

fn password(credentials: &FixtureCredentials) -> Credentials {
    Credentials::Password {
        username: credentials.username.clone(),
        password: SecretString::from(credentials.password.clone()),
    }
}

/// Connect options over the fixture, resolving unqualified names in
/// `catalog`.
pub fn options(fixture: &TrinoFixture, catalog: &str, read_only: bool) -> ConnectOptions {
    let liveness = test_liveness();
    ConnectOptions {
        target: ConnectTarget::Network(NetworkTarget {
            transport: direct(fixture.host(), fixture.http_port(), &liveness),
            credentials: password(&fixture.credentials()),
            database: Some(catalog.to_owned()),
            tls: TlsConfig::disabled(),
            options: Default::default(),
        }),
        workspace_settings: WorkspaceSettings::workspace(read_only),
        liveness,
        environment: ConnectEnvironment::new("test"),
    }
}

pub async fn start() -> TrinoFixture {
    TrinoFixture::start().await.expect("a Trino container")
}

pub async fn connect(fixture: &TrinoFixture, catalog: &str, read_only: bool) -> Arc<dyn Connection> {
    TrinoDriver
        .connect(options(fixture, catalog, read_only), CancellationToken::new())
        .await
        .expect("a connection")
}

pub async fn rows(connection: &dyn Connection, sql: &str) -> Vec<Vec<Value>> {
    connection
        .query_bound(&statement(sql), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("a read")
        .rows
}

pub async fn scalar(connection: &dyn Connection, sql: &str) -> Value {
    rows(connection, sql)
        .await
        .into_iter()
        .next()
        .and_then(|row| row.into_iter().next())
        .expect("one value")
}

/// Apply statements as one batch of `kind`, each unguarded.
pub async fn write(connection: &dyn Connection, kind: WriteKind, statements: &[&str]) {
    let steps = statements
        .iter()
        .map(|sql| GuardedStatement::unguarded(statement(sql)))
        .collect();
    let batch = WriteBatch::new(kind, TableRef::unqualified("t"), steps, ForeignKeyMode::Enforced);
    connection
        .write_batch(&batch, within(CALL))
        .await
        .expect("the write batch");
}
