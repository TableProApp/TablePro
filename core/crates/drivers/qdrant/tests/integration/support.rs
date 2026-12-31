//! What the Qdrant integration modules share: a connection over the
//! fixture's REST port, one-line reads and writes.

use std::sync::Arc;
use std::time::Duration;

use secrecy::SecretString;
use tablepro_core::meta::TableRef;
use tablepro_core::statement::{GuardedStatement, Statement, StatementBuilder};
use tablepro_core::{
    CallOptions, ConnectEnvironment, ConnectOptions, ConnectTarget, Connection, Credentials, DatabaseDriver,
    ForeignKeyMode, NetworkEndpoint, NetworkTarget, QueryResult, RowLimit, TlsConfig, Transport, WorkspaceSettings,
    WriteBatch, WriteKind, WriteReport,
};
use tablepro_driver_qdrant::QdrantDriver;
use tablepro_net::DirectTcpTransport;
use tablepro_test_fixtures::QdrantFixture;
use tablepro_test_support::conformance::test_liveness;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub const CALL: Duration = Duration::from_secs(30);

pub fn within(limit: Duration) -> CallOptions {
    CallOptions::new(Some(Instant::now() + limit), CancellationToken::new())
}

pub fn statement(sql: &str) -> Statement {
    let mut builder = StatementBuilder::new();
    builder.push_sql(sql);
    builder.finish()
}

/// A collection name no other test uses, so tests sharing a server never
/// meet.
pub fn unique(prefix: &str) -> String {
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    format!("tp_{prefix}_{}", &suffix[..12])
}

pub async fn start() -> QdrantFixture {
    QdrantFixture::start().await.expect("a Qdrant container")
}

pub async fn connect(fixture: &QdrantFixture, read_only: bool) -> Arc<dyn Connection> {
    let liveness = test_liveness();
    let endpoint = NetworkEndpoint::new(fixture.host(), fixture.port()).expect("a valid endpoint");
    let transport: Arc<dyn Transport> = Arc::new(DirectTcpTransport::new(endpoint, &liveness));
    let options = ConnectOptions {
        target: ConnectTarget::Network(NetworkTarget {
            transport,
            // A server with no API key takes an empty password.
            credentials: Credentials::Password {
                username: String::new(),
                password: SecretString::from(String::new()),
            },
            database: None,
            tls: TlsConfig::disabled(),
            options: Default::default(),
        }),
        workspace_settings: WorkspaceSettings::workspace(read_only),
        liveness,
        environment: ConnectEnvironment::new("test"),
    };
    QdrantDriver
        .connect(options, CancellationToken::new())
        .await
        .expect("a connection")
}

/// Run REST requests as one unguarded write batch.
pub async fn write_ok(connection: &dyn Connection, collection: &str, statements: &[&str]) -> WriteReport {
    let steps = statements
        .iter()
        .map(|sql| GuardedStatement::unguarded(statement(sql)))
        .collect();
    let batch = WriteBatch::new(
        WriteKind::RowChanges,
        TableRef::unqualified(collection),
        steps,
        ForeignKeyMode::Enforced,
    );
    connection.write_batch(&batch, within(CALL)).await.expect("the write")
}

pub async fn query(connection: &dyn Connection, sql: &str) -> QueryResult {
    connection
        .query_bound(&statement(sql), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("a read")
}
