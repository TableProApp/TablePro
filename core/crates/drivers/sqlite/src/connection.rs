use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use futures::future::BoxFuture;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection as SqlxConnection, SqlitePool, SqlitePoolOptions};
use sqlx::{Connection as _, Executor as _};
use tablepro_core::ddl::{InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::dump::{DumpCatalog, DumpScope};
use tablepro_core::meta::{
    IndexInfo, ObjectDefinition, ObjectInfo, ObjectScope, RowIdentity, SchemaInfo, TableEstimate, TableInfo, TableRef,
    TableStorage,
};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, ColumnInfo, CommitResolution, CommitToken, Connection, DriverError, EditorSession,
    EditorSessionOptions, FileEndpoint, FileOpenMode, ForeignKeyInfo, LinkState, LinkWatch, LivenessPolicy, LossPhase,
    OwnedCalls, QueryResult, ReadOnlyRefusal, ReadStatement, ResultSink, RowLimit, ServerInfo, StopReason,
    StreamSummary, TimeoutPhase, WorkspaceSettings, WriteAtomicity, WriteBatch, WriteKind, WriteLedger, WriteReport,
    bridged_sink, deadline_elapsed,
};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::catalog::{SqliteVersion, check_runtime_version};
use crate::create_file::make_file;
use crate::deadline;
use crate::dialect::SqliteDialect;
use crate::driver::WORKSPACE_POOL_MAX_SIZE;
use crate::editor_session::SqliteEditorSession;
use crate::errors::{map_error, map_open_error};
use crate::interrupt::{InterruptFlag, SqliteStop};
use crate::metadata;
use crate::open::connect_options;
use crate::result_stream::{StreamOutcome, collect, count, run_bound, run_script, stream_bound as stream_bound_rows};
use crate::sqlite_pooled::SqlitePooled;
use crate::sqlite_standalone::SqliteStandalone;
use crate::write_batch;

/// The workspace's link to one database file.
///
/// Its pool holds one connection: SQLite takes one writer at a time
/// anyway, and a single connection keeps a temporary table or an
/// attached database where the next call can see it.
#[derive(Debug)]
pub(crate) struct SqliteConnection {
    pool: SqlitePool,
    path: PathBuf,
    settings: WorkspaceSettings,
    liveness: LivenessPolicy,
    server_info: ServerInfo,
    dialect: Arc<SqliteDialect>,
    calls: OwnedCalls,
    link: LinkWatch,
    closed: AtomicBool,
}

impl SqliteConnection {
    pub(crate) async fn open(
        endpoint: &FileEndpoint,
        settings: WorkspaceSettings,
        liveness: LivenessPolicy,
    ) -> Result<Self, DriverError> {
        let path = endpoint.path().to_path_buf();
        // Until the pool holds a descriptor on the file, a header read
        // elsewhere in the process could close one and drop its locks.
        let opening = tablepro_core::opening_file().await;
        // SQLite would close a DuckDB file again on finding no database in
        // it, which drops the locks DuckDB holds on it.
        if tablepro_core::claimed_by_another(&path, crate::driver::ENGINE) {
            return Err(DriverError::Busy(tablepro_core::BusyReason::FileLocked));
        }
        let mode = endpoint.mode();
        if mode != FileOpenMode::OpenExisting {
            let target = path.clone();
            tokio::task::spawn_blocking(move || make_file(&target, mode))
                .await
                .map_err(|error| DriverError::Protocol(format!("creating the database file stopped: {error}")))??;
        }
        // A FIFO would hold the open, and every other engine's open behind
        // it, until something wrote to it.
        if std::fs::metadata(&path).is_ok_and(|metadata| !metadata.is_file()) {
            return Err(DriverError::NotADatabase { path });
        }
        let options = connect_options(&path, settings.read_only, settings.lock_timeout);
        let pool = SqlitePoolOptions::new()
            .max_connections(u32::try_from(WORKSPACE_POOL_MAX_SIZE).unwrap_or(1))
            .acquire_timeout(liveness.pool_wait)
            .after_connect(|connection, _| {
                Box::pin(async move {
                    crate::statement_limit::install(connection)
                        .await
                        .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
                    crate::attach_guard::install(connection)
                        .await
                        .map_err(|error| sqlx::Error::Protocol(error.to_string()))
                })
            })
            .connect_with(options)
            .await
            .map_err(|error| map_open_error(error, &path))?;
        drop(opening);

        let version = match check_file(&pool, &path).await {
            Ok(version) => version,
            Err(error) => {
                pool.close().await;
                return Err(error);
            }
        };
        let server_info = ServerInfo::library(
            "SQLite",
            version.to_string(),
            version.major,
            version.minor,
            version.patch,
        );
        Ok(Self {
            pool,
            path,
            settings,
            liveness,
            server_info,
            dialect: Arc::new(SqliteDialect::new(version)),
            calls: OwnedCalls::new(liveness.cancel_grace),
            link: LinkWatch::new(),
            closed: AtomicBool::new(false),
        })
    }

    fn options(&self, read_only: bool) -> SqliteConnectOptions {
        connect_options(&self.path, read_only, self.settings.lock_timeout)
    }

    fn ensure_open(&self) -> Result<(), DriverError> {
        match self.closed.load(Ordering::SeqCst) {
            true => Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            }),
            false => Ok(()),
        }
    }

    /// SQLite has no statement timeout of its own, so the workspace's is
    /// a deadline the progress handler enforces.
    fn statement_bounded(&self, options: CallOptions) -> CallOptions {
        let bound = Instant::now() + self.settings.statement_timeout;
        CallOptions::new(
            deadline::earliest(options.deadline(), Some(bound)),
            options.cancel().clone(),
        )
    }

    /// Wait for the workspace connection, for as long as the pool wait
    /// and the call's own bounds allow.
    async fn acquire(&self, options: &CallOptions) -> Result<SqlitePooled, DriverError> {
        self.ensure_open()?;
        tokio::select! {
            biased;
            () = options.cancel().cancelled() => Err(DriverError::Cancelled),
            () = deadline_elapsed(options.deadline()) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Statement,
                server_cancelled: false,
            }),
            acquired = self.pool.acquire() => acquired.map(SqlitePooled::new).map_err(map_error),
        }
    }

    async fn read<T, W>(&self, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: for<'c> FnOnce(&'c mut SqlxConnection) -> BoxFuture<'c, Result<T, DriverError>> + Send + 'static,
    {
        let options = self.statement_bounded(options);
        let pooled = self.acquire(&options).await?;
        self.run_on(options, pooled, ReadScope::Statements, work).await
    }

    async fn read_catalog<T, W>(&self, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: for<'c> FnOnce(&'c mut SqlxConnection) -> BoxFuture<'c, Result<T, DriverError>> + Send + 'static,
    {
        let options = self.statement_bounded(options);
        let pooled = self.acquire(&options).await?;
        self.run_on(options, pooled, ReadScope::Snapshot, work).await
    }

    /// Run one call's work on a connection the call holds, under the
    /// call's own stop.
    async fn run_on<T, W>(
        &self,
        options: CallOptions,
        pooled: SqlitePooled,
        scope: ReadScope,
        work: W,
    ) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: for<'c> FnOnce(&'c mut SqlxConnection) -> BoxFuture<'c, Result<T, DriverError>> + Send + 'static,
    {
        let flag = InterruptFlag::new();
        let stop = Arc::new(SqliteStop::new(flag.clone()));
        let lock_timeout = self.settings.lock_timeout;
        self.calls
            .run_read(options, pooled, stop, move |mut pooled, _request| async move {
                let result = match (flag.install(pooled.connection(), lock_timeout).await, scope) {
                    (Ok(()), ReadScope::Statements) => work(pooled.connection()).await,
                    (Ok(()), ReadScope::Snapshot) => in_snapshot(&mut pooled, &flag, work).await,
                    (Err(error), _) => Err(error),
                };
                (pooled, result)
            })
            .await
    }

    /// With the workspace connection busy, the file is opened on a
    /// connection of the probe's own and nothing more. Opening runs only
    /// pragmas that set flags on the connection, so it needs no lock. A
    /// SELECT would: SQLite 3.51 reads the schema before it compiles a
    /// connection's first SELECT (3.46 waited for a table name), and so
    /// waits out the lock the busy calls are waiting on.
    ///
    /// The open and its close run on a task of their own: dropped half
    /// made, a connection closes its file on its own thread after the
    /// probe has answered. A stop leaves them the cancel grace to finish.
    async fn probe_standalone(&self, options: &CallOptions) -> Result<(), DriverError> {
        if options.cancel().is_cancelled() {
            return Err(DriverError::Cancelled);
        }
        if options.deadline().is_some_and(|deadline| deadline <= Instant::now()) {
            return Err(DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            });
        }
        let options_for_probe = self.options(true);
        let path = self.path.clone();
        let mut probing = self.calls.spawn_owned(async move {
            let connection = SqlxConnection::connect_with(&options_for_probe)
                .await
                .map_err(|error| map_open_error(error, &path))?;
            connection.close().await.map_err(map_error)
        });
        let stopped = tokio::select! {
            biased;
            () = options.cancel().cancelled() => DriverError::Cancelled,
            () = deadline_elapsed(options.deadline()) => DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            },
            probed = &mut probing => return probed.map_err(|error| {
                DriverError::Protocol(format!("probing the database file stopped: {error}"))
            })?,
        };
        let _ = tokio::time::timeout(self.calls.cancel_grace(), probing).await;
        Err(stopped)
    }
}

pub(crate) fn stopped_before_running(reason: Option<StopReason>) -> DriverError {
    match reason {
        Some(StopReason::DeadlineElapsed) => DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: false,
        },
        Some(StopReason::Shutdown) => DriverError::ConnectionLost {
            during: LossPhase::Statement,
        },
        Some(StopReason::Cancelled) | None => DriverError::Cancelled,
    }
}

// Runs to its end whatever stops the read meanwhile: a connection dropped half made closes its file on its own thread,
// after the read has returned.
async fn open_standalone(options: SqliteConnectOptions, path: PathBuf) -> Result<SqlxConnection, DriverError> {
    let mut connection = SqlxConnection::connect_with(&options)
        .await
        .map_err(|error| map_open_error(error, &path))?;
    let installed = match crate::statement_limit::install(&mut connection).await {
        Ok(()) => crate::read_guard::install(&mut connection).await,
        Err(error) => Err(error),
    };
    match installed {
        Ok(()) => Ok(connection),
        Err(error) => {
            let _ = connection.close().await;
            Err(error)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadScope {
    Statements,
    Snapshot,
}

// One read transaction: a schema change by another connection between the statements of one catalog read cannot make
// it miss a table.
async fn in_snapshot<T, W>(pooled: &mut SqlitePooled, flag: &InterruptFlag, work: W) -> Result<T, DriverError>
where
    W: for<'c> FnOnce(&'c mut SqlxConnection) -> BoxFuture<'c, Result<T, DriverError>>,
{
    pooled
        .connection()
        .execute("SAVEPOINT tablepro_catalog")
        .await
        .map_err(map_error)?;
    let read = work(pooled.connection()).await;
    // A stop that ended the read must not stop its release, which would leave the read's lock held, and has to stand
    // again after it: the stop is what tells a lock wait it cut short from one that gave up.
    let stopped = flag.is_raised();
    flag.lower();
    if let Err(error) = pooled.connection().execute("RELEASE tablepro_catalog").await {
        tracing::warn!(%error, "a catalog read could not end its transaction; closing the connection");
        pooled.discard_on_release();
    }
    if stopped {
        flag.raise();
    }
    read
}

/// User SQL on a read connection, run only once SQLite reads it as one
/// statement.
async fn read_user_sql(
    connection: &mut SqlxConnection,
    flag: &InterruptFlag,
    lock_timeout: std::time::Duration,
    sql: &str,
    sink: &mut dyn ResultSink,
) -> Result<StreamOutcome, DriverError> {
    crate::result_stream::refuse_nul(sql)?;
    crate::read_guard::refuse_more_than_one(connection, sql).await?;
    // The count took the busy handler off.
    flag.install(connection, lock_timeout).await?;
    run_script(connection, sql, None, sink, || false).await
}

/// Read the file once, so a file that is not a database fails the
/// connect rather than the first browse, and refuse a library older
/// than the catalogue queries need.
///
/// Every statement here is part of the open, because which one reads
/// the file first depends on the library: SQLite 3.51 reads the schema
/// to compile `sqlite_version()`, 3.46 only for `sqlite_schema`.
async fn check_file(pool: &SqlitePool, path: &Path) -> Result<SqliteVersion, DriverError> {
    let version: String = sqlx::query_scalar("SELECT sqlite_version()")
        .fetch_one(pool)
        .await
        .map_err(|error| map_open_error(error, path))?;
    let version = SqliteVersion::parse(&version)
        .ok_or_else(|| DriverError::Protocol(format!("SQLite reported version {version:?}")))?;
    check_runtime_version(&version)?;
    sqlx::query("SELECT count(*) FROM sqlite_schema")
        .execute(pool)
        .await
        .map_err(|error| map_open_error(error, path))?;
    Ok(version)
}

#[async_trait]
impl Connection for SqliteConnection {
    fn server_info(&self) -> &ServerInfo {
        &self.server_info
    }

    fn dialect(&self) -> Arc<dyn SqlDialect> {
        self.dialect.clone()
    }

    fn read_only(&self) -> bool {
        self.settings.read_only
    }

    fn link_state(&self) -> LinkState {
        self.link.state()
    }

    fn lost(&self) -> WaitForCancellationFutureOwned {
        self.link.lost()
    }

    async fn probe(&self, options: CallOptions) -> Result<(), DriverError> {
        self.ensure_open()?;
        let probed = match self.pool.try_acquire() {
            Some(connection) => {
                let pooled = SqlitePooled::new(connection);
                self.run_on(options, pooled, ReadScope::Statements, |connection| {
                    Box::pin(async move { connection.execute("SELECT 1").await.map(|_| ()).map_err(map_error) })
                })
                .await
            }
            None => self.probe_standalone(&options).await,
        };
        // The connection's worker thread is gone, so nothing on this
        // link will answer again.
        if matches!(probed, Err(DriverError::ConnectionLost { .. })) {
            self.link.mark_lost();
        }
        probed
    }

    async fn list_schemas(&self, options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.read_catalog(options, |connection| Box::pin(metadata::list_schemas(connection)))
            .await
    }

    async fn list_objects(&self, scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        let scope = scope.clone();
        self.read_catalog(options, move |connection| {
            Box::pin(async move { metadata::list_objects(connection, &scope).await })
        })
        .await
    }

    async fn fetch_object_definition(
        &self,
        object: &ObjectInfo,
        options: CallOptions,
    ) -> Result<Option<ObjectDefinition>, DriverError> {
        let object = object.clone();
        self.read_catalog(options, move |connection| {
            Box::pin(async move { metadata::fetch_object_definition(connection, &object).await })
        })
        .await
    }

    async fn read_dump_catalog(&self, scope: &DumpScope, options: CallOptions) -> Result<DumpCatalog, DriverError> {
        let scope = scope.clone();
        self.read_catalog(options, move |connection| {
            Box::pin(async move { crate::dump::read_dump_catalog(connection, &scope).await })
        })
        .await
    }

    fn supports_file_backup(&self) -> bool {
        true
    }

    async fn backup_to_file(&self, destination: &Path, options: CallOptions) -> Result<(), DriverError> {
        self.ensure_open()?;
        if options.cancel().is_cancelled() {
            return Err(DriverError::Cancelled);
        }
        if options.deadline().is_some_and(|deadline| deadline <= Instant::now()) {
            return Err(DriverError::Timeout {
                phase: TimeoutPhase::Statement,
                server_cancelled: false,
            });
        }
        let source = self.path.clone();
        let target_path = destination.to_path_buf();
        let target = tokio::task::spawn_blocking(move || crate::backup::prepare_target(&source, &target_path))
            .await
            .map_err(|error| DriverError::Protocol(format!("preparing the backup stopped: {error}")))??;
        let partial_for_cleanup = target.partial.clone();
        let pooled = match self.acquire(&options).await {
            Ok(pooled) => pooled,
            Err(error) => {
                crate::backup::remove_partial_blocking(partial_for_cleanup).await;
                return Err(error);
            }
        };
        let flag = InterruptFlag::new();
        let stop = Arc::new(SqliteStop::new(flag.clone()));
        let lock_timeout = self.settings.lock_timeout;
        let finalize_started = Arc::new(AtomicBool::new(false));
        let finalize_in_task = Arc::clone(&finalize_started);
        let backed_up = self
            .calls
            .run_read(options, pooled, stop, move |mut pooled, request| {
                let target = target.clone();
                let finalize_started = finalize_in_task;
                async move {
                    let result = if request.is_requested() {
                        crate::backup::remove_partial_blocking(target.partial).await;
                        Err(stopped_before_running(request.reason()))
                    } else if let Err(error) = flag.install(pooled.connection(), lock_timeout).await {
                        crate::backup::remove_partial_blocking(target.partial).await;
                        Err(error)
                    } else {
                        match crate::backup::vacuum_into_new_file(
                            pooled.connection(),
                            &target.partial,
                            &target.destination,
                        )
                        .await
                        {
                            Ok(()) if request.is_requested() => {
                                crate::backup::remove_partial_blocking(target.partial).await;
                                Err(stopped_before_running(request.reason()))
                            }
                            Ok(()) => {
                                let fallback = target.partial.clone();
                                // Once true, finalize_target owns the partial file and is
                                // the only code allowed to remove or rename it.
                                finalize_started.store(true, Ordering::SeqCst);
                                match tokio::task::spawn_blocking(move || {
                                    crate::backup::finalize_target(&target, &request)
                                })
                                .await
                                {
                                    Ok(outcome) => outcome,
                                    Err(error) => {
                                        crate::backup::remove_partial_blocking(fallback).await;
                                        Err(DriverError::Protocol(format!("finishing the backup stopped: {error}")))
                                    }
                                }
                            }
                            Err(error) => Err(error),
                        }
                    };
                    (pooled, result)
                }
            })
            .await;
        if backed_up.is_err() && !finalize_started.load(Ordering::SeqCst) {
            crate::backup::remove_partial_blocking(partial_for_cleanup).await;
        }
        backed_up
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |connection| {
            Box::pin(async move { metadata::fetch_columns(connection, &table).await })
        })
        .await
    }

    async fn fetch_indexes(&self, table: &TableRef, options: CallOptions) -> Result<Vec<IndexInfo>, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |connection| {
            Box::pin(async move { metadata::fetch_indexes(connection, &table).await })
        })
        .await
    }

    async fn fetch_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<ForeignKeyInfo>, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |connection| {
            Box::pin(async move { metadata::fetch_foreign_keys(connection, &table).await })
        })
        .await
    }

    async fn fetch_outbound_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<OutboundForeignKey>, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |connection| {
            Box::pin(async move { metadata::fetch_outbound_foreign_keys(connection, &table).await })
        })
        .await
    }

    async fn fetch_inbound_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<InboundForeignKey>, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |connection| {
            Box::pin(async move { metadata::fetch_inbound_foreign_keys(connection, &table).await })
        })
        .await
    }

    async fn fetch_table_definition(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<TableDefinition, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |connection| {
            Box::pin(async move { metadata::fetch_table_definition(connection, &table).await })
        })
        .await
    }

    async fn row_identity(&self, table: &TableRef, options: CallOptions) -> Result<RowIdentity, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |connection| {
            Box::pin(async move { metadata::row_identity(connection, &table).await })
        })
        .await
    }

    async fn table_estimate(&self, table: &TableRef, options: CallOptions) -> Result<TableEstimate, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |connection| {
            Box::pin(async move { metadata::table_estimate(connection, &table).await })
        })
        .await
    }

    async fn table_info(&self, table: &TableRef, options: CallOptions) -> Result<TableInfo, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |connection| {
            Box::pin(async move { metadata::table_info(connection, &table).await })
        })
        .await
    }

    async fn table_storage(&self, table: &TableRef, options: CallOptions) -> Result<TableStorage, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |connection| {
            Box::pin(async move { metadata::table_storage(connection, &table).await })
        })
        .await
    }

    async fn query_bound(
        &self,
        statement: &Statement,
        limit: RowLimit,
        options: CallOptions,
    ) -> Result<QueryResult, DriverError> {
        let statement = statement.clone();
        self.read(options, move |connection| {
            Box::pin(async move { collect(connection, &statement, Some(limit)).await })
        })
        .await
    }

    // sqlx hands each row over as it decodes it, so the rows stream into the sink in batches as they
    // arrive instead of a whole page being collected and replayed. The sink bounds what one batch of
    // large values keeps, and a gone sink ends the read. The read holds the call's own interrupt flag
    // so a sink that stops stops the statement, not just the stream.
    async fn stream_bound(
        &self,
        statement: &Statement,
        limit: RowLimit,
        sink: &mut dyn ResultSink,
        options: CallOptions,
    ) -> Result<(), DriverError> {
        let options = self.statement_bounded(options);
        let pooled = self.acquire(&options).await?;
        let statement = statement.clone();
        let lock_timeout = self.settings.lock_timeout;
        let flag = InterruptFlag::new();
        let stop = Arc::new(SqliteStop::new(flag.clone()));
        bridged_sink(sink, |relay| {
            self.calls
                .run_read(options, pooled, stop, move |mut pooled, _request| async move {
                    let mut relay = relay;
                    let result = match flag.install(pooled.connection(), lock_timeout).await {
                        Ok(()) => {
                            stream_bound_rows(pooled.connection(), &statement, limit, relay.as_mut(), &flag).await
                        }
                        Err(error) => Err(error),
                    };
                    (pooled, result)
                })
        })
        .await
    }

    async fn count_rows(&self, statement: &Statement, options: CallOptions) -> Result<u64, DriverError> {
        let statement = statement.clone();
        self.read(options, move |connection| {
            Box::pin(async move { count(connection, &statement).await })
        })
        .await
    }

    async fn stream_read(
        &self,
        read: &ReadStatement,
        sink: Box<dyn ResultSink>,
        options: CallOptions,
    ) -> Result<StreamSummary, DriverError> {
        self.ensure_open()?;
        // Read-only at open, so user SQL that writes is refused by
        // SQLite itself for the whole read. A read stopped before it
        // starts opens nothing. One stopped during the open answers at
        // once and leaves the open running, and the close waits for it,
        // so no half-made connection is dropped with its file open.
        if options.cancel().is_cancelled() {
            return Err(DriverError::Cancelled);
        }
        if options.deadline().is_some_and(|deadline| deadline <= Instant::now()) {
            return Err(stopped_before_running(Some(StopReason::DeadlineElapsed)));
        }
        let (standalone, close) = SqliteStandalone::opening(open_standalone(self.options(true), self.path.clone()));
        let flag = InterruptFlag::new();
        let stop = Arc::new(SqliteStop::new(flag.clone()));
        let lock_timeout = self.settings.lock_timeout;
        let read = read.clone();
        let streamed = self
            .calls
            .run_read_then_close(
                options,
                standalone,
                stop,
                move |held, request| async move {
                    let mut sink = sink;
                    // A stop during the open answers at once: the open goes on, and the close waits for it.
                    let opened = tokio::select! {
                        biased;
                        opened = held.connection() => opened,
                        () = request.requested() => Err(stopped_before_running(request.reason())),
                    };
                    let result = match opened {
                        // A statement too short for the progress handler would run to its end and read as done.
                        Ok(_) if request.is_requested() => Err(stopped_before_running(request.reason())),
                        Ok(mut connection) => match flag.install(&mut connection, lock_timeout).await {
                            Ok(()) => match &read {
                                ReadStatement::Generated(statement) => {
                                    run_bound(&mut connection, statement, sink.as_mut()).await
                                }
                                ReadStatement::User(sql) => {
                                    read_user_sql(&mut connection, &flag, lock_timeout, sql.as_str(), sink.as_mut())
                                        .await
                                }
                            },
                            Err(error) => Err(error),
                        },
                        Err(error) => Err(error),
                    };
                    // The close waits on a statement still stepping for a sink that went away; the flag stops it.
                    flag.raise();
                    (held, result)
                },
                close,
            )
            .await?;
        // The sink stopped reading, so the read did not run to its end.
        if streamed.consumer_gone {
            return Err(DriverError::Cancelled);
        }
        Ok(StreamSummary::new(streamed.rows))
    }

    async fn write_batch(&self, batch: &WriteBatch, options: CallOptions) -> Result<WriteReport, DriverError> {
        if self.settings.read_only {
            return Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard));
        }
        if batch.is_empty() {
            return Ok(WriteReport::default());
        }
        // A schema change runs as long as it takes: a rebuild stopped
        // halfway by the statement timeout would only roll back.
        let options = match batch.kind {
            WriteKind::RowChanges => self.statement_bounded(options),
            WriteKind::SchemaChanges | WriteKind::DatabaseChanges => options,
        };
        let pooled = self.acquire(&options).await?;
        let ledger = Arc::new(WriteLedger::new(WriteAtomicity::Transactional));
        let flag = InterruptFlag::new();
        let stop = Arc::new(SqliteStop::new(flag.clone()));
        let lock_timeout = self.settings.lock_timeout;
        let batch = batch.clone();
        let recorded = ledger.clone();
        self.calls
            .run_write(options, pooled, stop, ledger, move |mut pooled, request| async move {
                let result = write_batch::run(&mut pooled, &batch, &recorded, &flag, &request, lock_timeout).await;
                (pooled, result)
            })
            .await
    }

    /// SQLite commits on the local file, so a COMMIT never goes out over
    /// a link that can fail, and there is no token to ask about.
    async fn resolve_commit(
        &self,
        _token: &CommitToken,
        _options: CallOptions,
    ) -> Result<CommitResolution, DriverError> {
        self.ensure_open()?;
        Ok(CommitResolution::Unresolvable)
    }

    async fn open_editor_session(
        &self,
        options: EditorSessionOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn EditorSession>, DriverError> {
        self.ensure_open()?;
        let session = SqliteEditorSession::open(
            &self.options(self.settings.read_only),
            &self.path,
            options,
            &self.liveness,
            self.settings.lock_timeout,
            cancel,
        )
        .await?;
        Ok(Arc::new(session))
    }

    async fn close(&self) -> Result<(), DriverError> {
        self.closed.store(true, Ordering::SeqCst);
        self.calls.shutdown().await;
        let _ = tokio::time::timeout(self.liveness.close_timeout, self.pool.close()).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use sqlx::sqlite::SqliteConnectOptions;

    use super::*;
    use crate::autocommit::is_autocommit;

    async fn in_transaction(connection: &mut SqlxConnection) -> Result<bool, DriverError> {
        let mut handle = connection.lock_handle().await.map_err(map_error)?;
        Ok(!is_autocommit(&mut handle))
    }

    #[tokio::test]
    async fn a_catalog_read_runs_in_one_transaction_and_ends_it() {
        let directory = tempfile::tempdir().unwrap();
        let options = SqliteConnectOptions::new()
            .filename(directory.path().join("snapshot.sqlite3"))
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        let mut pooled = SqlitePooled::new(pool.acquire().await.unwrap());
        let flag = InterruptFlag::new();

        let inside = in_snapshot(&mut pooled, &flag, |connection| Box::pin(in_transaction(connection))).await;
        let failed: Result<(), DriverError> =
            in_snapshot(&mut pooled, &flag, |_| Box::pin(async { Err(DriverError::Cancelled) })).await;

        assert_eq!(inside, Ok(true), "every statement of the read sees one snapshot");
        assert_eq!(failed, Err(DriverError::Cancelled));
        assert_eq!(
            in_transaction(pooled.connection()).await,
            Ok(false),
            "a read that failed still ends its transaction"
        );
    }
}
