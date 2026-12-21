//! What the SQLite integration cases share: a database file that exists
//! before the driver opens it, connecting, and running plain SQL.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::meta::TableRef;
use tablepro_core::statement::{GuardedStatement, Statement, StatementBuilder};
use tablepro_core::{
    CallOptions, ConnectEnvironment, ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverError,
    EditorSession, FileEndpoint, ForeignKeyMode, QueryResult, ResultEvent, ResultSink, RowLimit, RunOptions,
    RunSummary, ServerCode, SinkFlow, UserSql, WorkspaceSettings, WriteBatch, WriteKind, WriteReport,
};
use tablepro_driver_sqlite::SqliteDriver;
use tablepro_test_support::conformance::test_liveness;
use tempfile::TempDir;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::sqlite_engine::create_database;

/// A database file in a directory of its own, removed with it.
pub struct TestFile {
    directory: TempDir,
    pub path: PathBuf,
}

impl TestFile {
    pub async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("test.sqlite3");
        create_database(&path).await.unwrap();
        Self { directory, path }
    }

    pub fn directory(&self) -> &Path {
        self.directory.path()
    }

    pub fn endpoint(&self) -> FileEndpoint {
        FileEndpoint::open_existing(self.path.clone()).unwrap()
    }

    pub async fn open(&self) -> Arc<dyn Connection> {
        connect(self.endpoint(), writable()).await.unwrap()
    }
}

pub fn writable() -> WorkspaceSettings {
    WorkspaceSettings::workspace(false)
}

pub fn options(endpoint: FileEndpoint, settings: WorkspaceSettings) -> ConnectOptions {
    ConnectOptions {
        target: ConnectTarget::File(endpoint),
        workspace_settings: settings,
        liveness: test_liveness(),
        environment: ConnectEnvironment::new("test"),
    }
}

pub async fn connect(endpoint: FileEndpoint, settings: WorkspaceSettings) -> Result<Arc<dyn Connection>, DriverError> {
    SqliteDriver
        .connect(options(endpoint, settings), CancellationToken::new())
        .await
}

pub async fn assert_refused_as_malformed(file: &TestFile) {
    let opened = connect(file.endpoint(), writable()).await.map(|_| ());
    assert!(
        matches!(&opened, Err(DriverError::Server(diagnostics))
            if matches!(diagnostics.code, Some(ServerCode::Sqlite { primary: 11, .. }))),
        "{opened:?}"
    );
}

/// How many of this process's descriptors have `path` open. A macOS descriptor reads as its file only once opened again
/// through `/dev/fd`; a Linux one's link names the file.
#[cfg(unix)]
pub fn descriptors_on(path: &Path) -> usize {
    use std::os::unix::fs::MetadataExt;
    let file = std::fs::metadata(path).unwrap();
    let listed = if cfg!(target_os = "macos") {
        "/dev/fd"
    } else {
        "/proc/self/fd"
    };
    let of = |fd: &str| match cfg!(target_os = "macos") {
        true => std::fs::File::open(format!("/dev/fd/{fd}")).and_then(|copy| copy.metadata()),
        false => std::fs::metadata(format!("/proc/self/fd/{fd}")),
    };
    std::fs::read_dir(listed)
        .unwrap()
        .filter_map(|entry| of(&entry.ok()?.file_name().to_string_lossy()).ok())
        .filter(|held| (held.dev(), held.ino()) == (file.dev(), file.ino()))
        .count()
}

/// A call bound loose enough for a loaded machine.
pub fn call() -> CallOptions {
    CallOptions::new(Some(Instant::now() + Duration::from_secs(30)), CancellationToken::new())
}

pub fn statement(sql: &str) -> Statement {
    let mut builder = StatementBuilder::new();
    builder.push_sql(sql);
    builder.finish()
}

pub fn batch(kind: WriteKind, statements: &[&str]) -> WriteBatch {
    let steps = statements
        .iter()
        .map(|sql| GuardedStatement::unguarded(statement(sql)))
        .collect();
    WriteBatch::new(kind, TableRef::unqualified("t"), steps, ForeignKeyMode::Enforced)
}

/// Run DDL and data changes through the save path.
pub async fn apply(connection: &dyn Connection, statements: &[&str]) -> Result<WriteReport, DriverError> {
    connection
        .write_batch(&batch(WriteKind::SchemaChanges, statements), call())
        .await
}

pub async fn query(connection: &dyn Connection, sql: &str) -> QueryResult {
    connection
        .query_bound(&statement(sql), RowLimit::EDITOR_DEFAULT, call())
        .await
        .unwrap()
}

/// The events one editor run sent.
#[derive(Debug, Clone, Default)]
pub struct Collected(Arc<Mutex<Vec<ResultEvent>>>);

impl Collected {
    pub fn sink(&self) -> Box<dyn ResultSink> {
        Box::new(CollectingSink(self.clone(), None))
    }

    /// Cancels `cancel` when the first result set starts, as a Stop
    /// pressed while the first rows come in.
    pub fn cancelling(&self, cancel: CancellationToken) -> Box<dyn ResultSink> {
        Box::new(CollectingSink(self.clone(), Some(cancel)))
    }

    pub fn events(&self) -> Vec<ResultEvent> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn rows(&self) -> Vec<Vec<tablepro_core::Value>> {
        self.events()
            .into_iter()
            .filter_map(|event| match event {
                ResultEvent::Rows(batch) => Some(batch.into_rows()),
                _ => None,
            })
            .flatten()
            .collect()
    }
}

struct CollectingSink(Collected, Option<CancellationToken>);

#[async_trait]
impl ResultSink for CollectingSink {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        if let (ResultEvent::ResultSetStarted { .. }, Some(cancel)) = (&event, &self.1) {
            cancel.cancel();
        }
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner).push(event);
        SinkFlow::Continue
    }
}

pub async fn run(session: &dyn EditorSession, sql: &str) -> (RunSummary, Collected) {
    run_with(session, sql, RunOptions::new(CancellationToken::new())).await
}

pub async fn run_with(session: &dyn EditorSession, sql: &str, options: RunOptions) -> (RunSummary, Collected) {
    let collected = Collected::default();
    let summary = session.run(UserSql::new(sql), options, collected.sink()).await.unwrap();
    (summary, collected)
}
