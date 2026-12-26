//! What the libSQL integration modules share: targets over the
//! fixture's ports, one-line calls, and a sink that keeps what it gets.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use secrecy::SecretString;
use tablepro_core::statement::{GuardedStatement, Statement, StatementBuilder};
use tablepro_core::{
    CallOptions, ConnectEnvironment, ConnectOptions, ConnectTarget, Connection, Credentials, DatabaseDriver,
    DriverError, EditorSession, EditorSessionOptions, ForeignKeyMode, LivenessPolicy, NetworkEndpoint, NetworkTarget,
    ResultEvent, ResultSink, RowLimit, RunEnd, RunOptions, RunSummary, SinkFlow, TableRef, TlsConfig, Transport,
    UserSql, Value, WorkspaceSettings, WriteBatch, WriteKind, WriteReport,
};
use tablepro_driver_libsql::LibsqlDriver;
use tablepro_net::DirectTcpTransport;
use tablepro_test_fixtures::LibsqlFixture;
use tablepro_test_support::FaultTransport;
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

pub fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn direct(host: &str, port: u16, liveness: &LivenessPolicy) -> Arc<dyn Transport> {
    let endpoint = NetworkEndpoint::new(host, port).expect("a valid endpoint");
    Arc::new(DirectTcpTransport::new(endpoint, liveness))
}

/// A token goes where a password does, with no user name.
pub fn token(token: &str) -> Credentials {
    Credentials::Password {
        username: String::new(),
        password: SecretString::from(token.to_owned()),
    }
}

pub fn options_over(
    transport: Arc<dyn Transport>,
    credentials: Credentials,
    tls: TlsConfig,
    settings: WorkspaceSettings,
    liveness: LivenessPolicy,
) -> ConnectOptions {
    ConnectOptions {
        target: ConnectTarget::Network(NetworkTarget {
            transport,
            credentials,
            database: None,
            tls,
            options: Default::default(),
        }),
        workspace_settings: settings,
        liveness,
        environment: ConnectEnvironment::new("test"),
    }
}

pub fn fixture_options(fixture: &LibsqlFixture, settings: WorkspaceSettings) -> ConnectOptions {
    let liveness = test_liveness();
    options_over(
        direct(fixture.host(), fixture.port(), &liveness),
        token(fixture.token()),
        TlsConfig::disabled(),
        settings,
        liveness,
    )
}

/// The fixture's server over a route the test can break.
pub fn faulty_options(
    fixture: &LibsqlFixture,
    settings: WorkspaceSettings,
    liveness: LivenessPolicy,
) -> (ConnectOptions, Arc<FaultTransport>) {
    let endpoint = NetworkEndpoint::new(fixture.host(), fixture.port()).expect("a valid endpoint");
    let fault = Arc::new(FaultTransport::direct(endpoint, &liveness).expect("a fault transport"));
    let options = options_over(
        fault.clone(),
        token(fixture.token()),
        TlsConfig::disabled(),
        settings,
        liveness,
    );
    (options, fault)
}

pub async fn start() -> LibsqlFixture {
    LibsqlFixture::start().await.expect("a libSQL container")
}

pub async fn connect_with(options: ConnectOptions) -> Arc<dyn Connection> {
    LibsqlDriver
        .connect(options, CancellationToken::new())
        .await
        .expect("a connection")
}

pub async fn connect(fixture: &LibsqlFixture, read_only: bool) -> Arc<dyn Connection> {
    connect_with(fixture_options(fixture, WorkspaceSettings::workspace(read_only))).await
}

pub fn table(name: &str) -> TableRef {
    TableRef::unqualified(name)
}

/// Run statements as one schema-change batch, for setup.
pub async fn setup(connection: &dyn Connection, statements: &[&str]) {
    apply(connection, WriteKind::SchemaChanges, statements)
        .await
        .expect("the setup statements");
}

pub async fn apply(
    connection: &dyn Connection,
    kind: WriteKind,
    statements: &[&str],
) -> Result<WriteReport, DriverError> {
    let mut batch = batch(statements);
    batch.kind = kind;
    connection.write_batch(&batch, within(CALL)).await
}

/// Row changes, each statement unguarded.
pub fn batch(statements: &[&str]) -> WriteBatch {
    let steps = statements
        .iter()
        .map(|sql| GuardedStatement::unguarded(statement(sql)))
        .collect();
    WriteBatch::new(
        WriteKind::RowChanges,
        TableRef::unqualified("t"),
        steps,
        ForeignKeyMode::Enforced,
    )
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

pub async fn count(connection: &dyn Connection, sql: &str) -> u64 {
    scalar(connection, sql).await.as_exact_u64().expect("a count")
}

pub async fn session(connection: &dyn Connection) -> Arc<dyn EditorSession> {
    connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .expect("an editor session")
}

/// The events of one run, kept after the sink is gone.
#[derive(Debug, Clone, Default)]
pub struct Events(Arc<Mutex<Vec<ResultEvent>>>);

impl Events {
    pub fn all(&self) -> Vec<ResultEvent> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn rows(&self) -> Vec<Vec<Value>> {
        self.all()
            .into_iter()
            .filter_map(|event| match event {
                ResultEvent::Rows(batch) => Some(batch.into_rows()),
                _ => None,
            })
            .flatten()
            .collect()
    }
}

struct EventSink(Events);

#[async_trait]
impl ResultSink for EventSink {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner).push(event);
        SinkFlow::Continue
    }
}

pub async fn try_run(
    session: &dyn EditorSession,
    sql: &str,
    options: RunOptions,
) -> (Result<RunSummary, DriverError>, Events) {
    let events = Events::default();
    let ran = session
        .run(UserSql::new(sql), options, Box::new(EventSink(events.clone())))
        .await;
    (ran, events)
}

pub async fn run_with(session: &dyn EditorSession, sql: &str, options: RunOptions) -> (RunSummary, Events) {
    let (ran, events) = try_run(session, sql, options).await;
    (ran.expect("the session ran the statement"), events)
}

pub async fn run(session: &dyn EditorSession, sql: &str) -> (RunSummary, Events) {
    run_with(session, sql, RunOptions::new(CancellationToken::new())).await
}

pub async fn run_ok(session: &dyn EditorSession, sql: &str) -> Events {
    let (summary, events) = run(session, sql).await;
    assert_eq!(summary.end, RunEnd::Completed, "`{sql}` did not complete");
    events
}
