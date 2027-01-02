use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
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
    EditorSessionOptions, EngineStop, ForeignKeyInfo, LinkState, LinkWatch, LoginTimeout, LossPhase, OwnedCalls,
    QueryResult, ReadOnlyRefusal, ReadStatement, ResultSink, RowLimit, ServerInfo, StopDelivery, StreamSummary,
    WorkspaceSettings, WriteAtomicity, WriteBatch, WriteKind, WriteLedger, WriteReport, bridged_sink,
};
use tablepro_net::http::HttpCall;
use tablepro_sqlite_dialect::{SqliteDialect, SqliteVersion, metadata, read_dump_catalog};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::catalog::StreamCatalog;
use crate::editor_session::LibsqlEditorSession;
use crate::endpoint::LibsqlEndpoint;
use crate::result_stream;
use crate::stream::HranaStream;
use crate::write_batch::{self, stop_cause};

/// A workspace's link to one server. Every call runs on a stream of its
/// own, over whichever pooled HTTP connection is free.
pub(crate) struct LibsqlConnection {
    endpoint: Arc<LibsqlEndpoint>,
    calls: OwnedCalls,
    settings: WorkspaceSettings,
    server: ServerInfo,
    dialect: Arc<SqliteDialect>,
    link: LinkWatch,
    closed: AtomicBool,
}

/// Dropping the request is the stop: the server ends the statement when
/// its connection closes. Nothing else goes out, so nothing can arrive
/// late.
struct RequestStop;

#[async_trait]
impl EngineStop for RequestStop {
    fn delivery(&self) -> StopDelivery {
        StopDelivery::InBand
    }

    async fn stop(&self) -> Result<(), DriverError> {
        Ok(())
    }

    fn acknowledged(&self, _error: &DriverError) -> bool {
        false
    }
}

impl LibsqlConnection {
    pub(crate) fn new(endpoint: Arc<LibsqlEndpoint>, settings: WorkspaceSettings, version: SqliteVersion) -> Self {
        Self {
            calls: OwnedCalls::new(endpoint.liveness().cancel_grace),
            endpoint,
            settings,
            server: ServerInfo::new(
                "libSQL",
                version.to_string(),
                version.major,
                version.minor,
                version.patch,
            ),
            dialect: Arc::new(SqliteDialect::libsql_server(version)),
            link: LinkWatch::new(),
            closed: AtomicBool::new(false),
        }
    }

    fn ensure_open(&self) -> Result<(), DriverError> {
        match self.closed.load(Ordering::SeqCst) {
            true => Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            }),
            false => Ok(()),
        }
    }

    /// The protocol has no statement timeout, so the workspace's is a
    /// deadline the driver keeps.
    fn statement_bounded(&self, options: CallOptions) -> CallOptions {
        let bound = Instant::now() + self.settings.statement_timeout;
        let deadline = options.deadline().map_or(bound, |deadline| deadline.min(bound));
        CallOptions::new(Some(deadline), options.cancel().clone())
    }

    /// Run one read on a stream of its own, on a task that outlives the
    /// caller. A stop drops the request.
    async fn read<T, W, Fut>(&self, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(HranaStream) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, DriverError>> + Send + 'static,
    {
        self.ensure_open()?;
        let stream = HranaStream::new(self.endpoint.clone());
        let outcome = self
            .calls
            .run_read(
                options,
                HttpCall::new(),
                Arc::new(RequestStop),
                move |call, request| async move {
                    let result = tokio::select! {
                        biased;
                        result = work(stream) => result,
                        () = request.requested() => Err(stop_cause(request.reason())),
                    };
                    (call, result)
                },
            )
            .await;
        self.settle(outcome).await
    }

    /// Every query of the read sees one snapshot.
    async fn read_catalog<T, W, Fut>(&self, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(StreamCatalog<HranaStream>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, DriverError>> + Send + 'static,
    {
        self.read(self.statement_bounded(options), move |stream| {
            work(StreamCatalog::snapshot(stream))
        })
        .await
    }

    /// Decide whether a failed call means the link itself is gone: a
    /// request of its own answers within the cancel grace, or the route
    /// is dead.
    async fn settle<T>(&self, outcome: Result<T, DriverError>) -> Result<T, DriverError> {
        let error = match outcome {
            Ok(value) => return Ok(value),
            Err(error) => self.endpoint.explain(error).await,
        };
        if !error.cause().suspects_link(LoginTimeout::SaysNothing) {
            return Err(error);
        }
        let checked = self.endpoint.check(self.endpoint.liveness().cancel_grace).await;
        let lost = checked.is_err_and(|failure| failure.means_link_lost());
        if lost {
            self.link.mark_lost();
        }
        Err(match error {
            DriverError::Timeout { .. } if lost => DriverError::ConnectionLost {
                during: LossPhase::Statement,
            },
            // The server answers, so it saw the request close, which is
            // where it stops the statement.
            DriverError::Timeout { phase, .. } => DriverError::Timeout {
                phase,
                server_cancelled: true,
            },
            other => other,
        })
    }
}

#[async_trait]
impl Connection for LibsqlConnection {
    fn server_info(&self) -> &ServerInfo {
        &self.server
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
        let bound = options
            .deadline()
            .map_or(self.endpoint.liveness().probe_timeout, |deadline| {
                deadline.saturating_duration_since(Instant::now())
            });
        let outcome = tokio::select! {
            () = options.cancel().cancelled() => Err(DriverError::Cancelled),
            outcome = self.endpoint.check(bound) => outcome,
        };
        let outcome = match outcome {
            Err(error) => Err(self.endpoint.explain(error).await),
            ok => ok,
        };
        if let Err(error) = &outcome
            && error.means_link_lost()
        {
            self.link.mark_lost();
        }
        outcome
    }

    async fn list_schemas(&self, options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.read_catalog(options, move |mut catalog| async move {
            metadata::list_schemas(&mut catalog).await
        })
        .await
    }

    async fn list_objects(&self, scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        let scope = scope.clone();
        self.read_catalog(options, move |mut catalog| async move {
            metadata::list_objects(&mut catalog, &scope).await
        })
        .await
    }

    async fn lists_every_table(&self, _scope: &ObjectScope, _options: CallOptions) -> Result<bool, DriverError> {
        Ok(true)
    }

    async fn fetch_object_definition(
        &self,
        object: &ObjectInfo,
        options: CallOptions,
    ) -> Result<Option<ObjectDefinition>, DriverError> {
        let object = object.clone();
        self.read_catalog(options, move |mut catalog| async move {
            metadata::fetch_object_definition(&mut catalog, &object).await
        })
        .await
    }

    async fn read_dump_catalog(&self, scope: &DumpScope, options: CallOptions) -> Result<DumpCatalog, DriverError> {
        let scope = scope.clone();
        self.read_catalog(options, move |mut catalog| async move {
            read_dump_catalog(&mut catalog, &scope).await
        })
        .await
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |mut catalog| async move {
            metadata::fetch_columns(&mut catalog, &table).await
        })
        .await
    }

    async fn fetch_indexes(&self, table: &TableRef, options: CallOptions) -> Result<Vec<IndexInfo>, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |mut catalog| async move {
            metadata::fetch_indexes(&mut catalog, &table).await
        })
        .await
    }

    async fn fetch_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<ForeignKeyInfo>, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |mut catalog| async move {
            metadata::fetch_foreign_keys(&mut catalog, &table).await
        })
        .await
    }

    async fn fetch_outbound_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<OutboundForeignKey>, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |mut catalog| async move {
            metadata::fetch_outbound_foreign_keys(&mut catalog, &table).await
        })
        .await
    }

    async fn fetch_inbound_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<InboundForeignKey>, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |mut catalog| async move {
            metadata::fetch_inbound_foreign_keys(&mut catalog, &table).await
        })
        .await
    }

    async fn fetch_table_definition(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<TableDefinition, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |mut catalog| async move {
            metadata::fetch_table_definition(&mut catalog, &table).await
        })
        .await
    }

    async fn row_identity(&self, table: &TableRef, options: CallOptions) -> Result<RowIdentity, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |mut catalog| async move {
            metadata::row_identity(&mut catalog, &table).await
        })
        .await
    }

    async fn table_estimate(&self, table: &TableRef, options: CallOptions) -> Result<TableEstimate, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |mut catalog| async move {
            metadata::table_estimate(&mut catalog, &table).await
        })
        .await
    }

    async fn table_info(&self, table: &TableRef, options: CallOptions) -> Result<TableInfo, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |mut catalog| async move {
            metadata::table_info(&mut catalog, &table).await
        })
        .await
    }

    async fn table_storage(&self, table: &TableRef, options: CallOptions) -> Result<TableStorage, DriverError> {
        let table = table.clone();
        self.read_catalog(options, move |mut catalog| async move {
            metadata::table_storage(&mut catalog, &table).await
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
        self.read(self.statement_bounded(options), move |mut stream| async move {
            result_stream::collect(&mut stream, &statement, limit).await
        })
        .await
    }

    async fn stream_bound(
        &self,
        statement: &Statement,
        limit: RowLimit,
        sink: &mut dyn ResultSink,
        options: CallOptions,
    ) -> Result<(), DriverError> {
        let statement = statement.clone();
        let options = self.statement_bounded(options);
        bridged_sink(sink, |mut relay| {
            self.read(options, move |mut stream| async move {
                result_stream::stream_bound(&mut stream, &statement, limit, relay.as_mut()).await
            })
        })
        .await
    }

    async fn count_rows(&self, statement: &Statement, options: CallOptions) -> Result<u64, DriverError> {
        let statement = statement.clone();
        self.read(self.statement_bounded(options), move |mut stream| async move {
            result_stream::count(&mut stream, &statement).await
        })
        .await
    }

    /// An export can take minutes, so only the caller's own bounds hold.
    async fn stream_read(
        &self,
        read: &ReadStatement,
        mut sink: Box<dyn ResultSink>,
        options: CallOptions,
    ) -> Result<StreamSummary, DriverError> {
        let read = read.clone();
        self.read(options, move |mut stream| async move {
            result_stream::stream_read(&mut stream, &read, sink.as_mut()).await
        })
        .await
    }

    async fn write_batch(&self, batch: &WriteBatch, options: CallOptions) -> Result<WriteReport, DriverError> {
        self.ensure_open()?;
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
        let ledger = Arc::new(WriteLedger::new(WriteAtomicity::Transactional));
        let stream = HranaStream::new(self.endpoint.clone());
        let batch = batch.clone();
        let recorded = ledger.clone();
        let outcome = self
            .calls
            .run_write(
                options,
                HttpCall::new(),
                Arc::new(RequestStop),
                ledger,
                move |call, request| async move {
                    let result = write_batch::run(stream, &batch, &recorded, &request).await;
                    (call, result)
                },
            )
            .await;
        self.settle(outcome).await
    }

    /// The server keeps no record of a transaction once it is over.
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
        let session =
            LibsqlEditorSession::open(self.endpoint.clone(), options, self.settings.read_only, cancel).await?;
        Ok(Arc::new(session))
    }

    async fn close(&self) -> Result<(), DriverError> {
        if !self.closed.swap(true, Ordering::SeqCst) {
            self.calls.shutdown().await;
        }
        Ok(())
    }
}
