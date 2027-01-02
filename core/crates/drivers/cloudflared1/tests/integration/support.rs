//! What the live D1 tests share: the database they reach, one-line
//! calls, and a sink that keeps what it gets.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use secrecy::SecretString;
use tablepro_core::browse::{PageRead, PageRequest, SortKey, read_page};
use tablepro_core::filter::FilterSet;
use tablepro_core::meta::{PagePosition, RowIdentity};
use tablepro_core::statement::{GuardedStatement, Statement, StatementBuilder};
use tablepro_core::{
    CallOptions, ColumnInfo, ConnectEnvironment, ConnectOptions, ConnectTarget, Connection, Credentials,
    DatabaseDriver, EditorSession, EditorSessionOptions, ForeignKeyMode, NetworkEndpoint, NetworkTarget, ResultEvent,
    ResultSink, RowLimit, RunOptions, RunSummary, SinkFlow, TableRef, TlsConfig, Transport, UserSql, Value,
    WorkspaceSettings, WriteBatch, WriteKind,
};
use tablepro_driver_cloudflared1::CloudflareD1Driver;
use tablepro_net::DirectTcpTransport;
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

/// A real D1 database. The host is the Cloudflare API, overridable for a
/// gateway.
#[derive(Clone)]
pub struct Live {
    host: String,
    account: String,
    database: String,
    token: SecretString,
}

pub fn live() -> Option<Live> {
    Some(Live {
        host: std::env::var("TABLEPRO_D1_HOST").unwrap_or_else(|_| "api.cloudflare.com".to_owned()),
        account: std::env::var("TABLEPRO_D1_ACCOUNT").ok()?,
        database: std::env::var("TABLEPRO_D1_DATABASE").ok()?,
        token: SecretString::from(std::env::var("TABLEPRO_D1_TOKEN").ok()?),
    })
}

impl Live {
    pub fn with_token(&self, token: &str) -> Self {
        Self {
            token: SecretString::from(token.to_owned()),
            ..self.clone()
        }
    }

    pub fn with_database(&self, database: &str) -> Self {
        Self {
            database: database.to_owned(),
            ..self.clone()
        }
    }

    pub fn options(&self, read_only: bool) -> ConnectOptions {
        let liveness = test_liveness();
        let endpoint = NetworkEndpoint::new(&self.host, 443).expect("a valid endpoint");
        let transport: Arc<dyn Transport> = Arc::new(DirectTcpTransport::new(endpoint, &liveness));
        ConnectOptions {
            target: ConnectTarget::Network(NetworkTarget {
                transport,
                credentials: Credentials::Password {
                    username: self.account.clone(),
                    password: self.token.clone(),
                },
                database: Some(self.database.clone()),
                tls: TlsConfig::verify_full(),
                options: Default::default(),
            }),
            workspace_settings: WorkspaceSettings::workspace(read_only),
            liveness,
            environment: ConnectEnvironment::new("test"),
        }
    }
}

pub async fn connect(live: &Live, read_only: bool) -> Arc<dyn Connection> {
    CloudflareD1Driver
        .connect(live.options(read_only), CancellationToken::new())
        .await
        .expect("a connection")
}

pub async fn close(connection: Arc<dyn Connection>) {
    connection.close().await.expect("a close");
}

pub async fn setup(connection: &dyn Connection, statements: &[&str]) {
    let steps = statements
        .iter()
        .map(|sql| GuardedStatement::unguarded(statement(sql)))
        .collect();
    let batch = WriteBatch::new(
        WriteKind::SchemaChanges,
        TableRef::unqualified("t"),
        steps,
        ForeignKeyMode::Enforced,
    );
    connection
        .write_batch(&batch, within(CALL))
        .await
        .expect("the setup statements");
}

/// Row changes on `table`, each of which has to touch one row.
pub fn save(table: &TableRef, statements: Vec<Statement>) -> WriteBatch {
    let steps = statements
        .into_iter()
        .map(|statement| GuardedStatement::affecting_exactly(statement, 1))
        .collect();
    WriteBatch::new(WriteKind::RowChanges, table.clone(), steps, ForeignKeyMode::Enforced)
}

pub async fn rows(connection: &dyn Connection, sql: &str) -> Vec<Vec<Value>> {
    connection
        .query_bound(&statement(sql), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("a read")
        .rows
}

/// A table as the grid knows it.
pub struct Browsed {
    pub table: TableRef,
    pub columns: Vec<ColumnInfo>,
    pub identity: RowIdentity,
}

pub async fn browsed(connection: &dyn Connection, name: &str) -> Browsed {
    let table = TableRef::unqualified(name);
    Browsed {
        columns: connection
            .fetch_columns(&table, within(CALL))
            .await
            .expect("the columns"),
        identity: connection
            .row_identity(&table, within(CALL))
            .await
            .expect("the row identity"),
        table,
    }
}

impl Browsed {
    pub async fn page(
        &self,
        connection: &dyn Connection,
        filter: &FilterSet,
        sort: &[SortKey],
        position: &PagePosition,
        limit: u64,
    ) -> PageRead {
        let request = PageRequest {
            table: &self.table,
            columns: &self.columns,
            filter,
            sort,
            identity: &self.identity,
            position,
            limit,
        };
        read_page::<Box<dyn std::error::Error + Send + Sync>>(connection, &request, &within(CALL))
            .await
            .expect("a page")
    }
}

pub async fn session(connection: &dyn Connection) -> Arc<dyn EditorSession> {
    connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .expect("an editor session")
}

#[derive(Debug, Clone, Default)]
pub struct Events(Arc<Mutex<Vec<ResultEvent>>>);

impl Events {
    pub fn rows(&self) -> Vec<Vec<Value>> {
        let events = self.0.lock().unwrap_or_else(PoisonError::into_inner).clone();
        events
            .into_iter()
            .filter_map(|event| match event {
                ResultEvent::Rows(batch) => Some(batch.into_rows()),
                _ => None,
            })
            .flatten()
            .collect()
    }
}

impl Events {
    pub fn notices(&self) -> Vec<String> {
        let events = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        events
            .iter()
            .filter_map(|event| match event {
                ResultEvent::Notice(notice) => Some(notice.message.clone()),
                _ => None,
            })
            .collect()
    }
}

pub struct EventSink(pub Events);

#[async_trait]
impl ResultSink for EventSink {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner).push(event);
        SinkFlow::Continue
    }
}

pub async fn run_with(session: &dyn EditorSession, sql: &str, options: RunOptions) -> (RunSummary, Events) {
    let events = Events::default();
    let summary = session
        .run(UserSql::new(sql), options, Box::new(EventSink(events.clone())))
        .await
        .expect("the session ran the statement");
    (summary, events)
}

pub async fn run(session: &dyn EditorSession, sql: &str) -> (RunSummary, Events) {
    run_with(session, sql, RunOptions::new(CancellationToken::new())).await
}
