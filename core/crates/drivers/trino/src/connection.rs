use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_core::ddl::{InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{IndexInfo, ObjectInfo, ObjectScope, RowIdentity, SchemaInfo, TableEstimate, TableRef};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, ColumnInfo, CommitResolution, CommitToken, Connection, DriverError, EditorSession,
    EditorSessionOptions, ForeignKeyInfo, LinkState, LinkWatch, LoginTimeout, LossPhase, OwnedCalls, ReadStatement,
    ResultSink, RowLimit, ServerInfo, StreamSummary, WorkspaceSettings, WriteAtomicity, WriteBatch, WriteLedger,
    WriteReport, bridged_sink,
};
use tablepro_net::http::HttpCall;
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::cancel::TrinoStop;
use crate::client::TrinoClient;
use crate::dialect::TrinoDialect;
use crate::editor_session::TrinoEditorSession;
use crate::endpoint::TrinoEndpoint;
use crate::{catalog, result_stream, write_batch};

/// A workspace's link to one Trino coordinator.
pub(crate) struct TrinoConnection {
    endpoint: Arc<TrinoEndpoint>,
    calls: OwnedCalls,
    settings: WorkspaceSettings,
    server: ServerInfo,
    dialect: Arc<TrinoDialect>,
    link: LinkWatch,
    closed: AtomicBool,
}

impl TrinoConnection {
    pub(crate) fn new(endpoint: Arc<TrinoEndpoint>, settings: WorkspaceSettings, server: ServerInfo) -> Self {
        let grace = endpoint.liveness().cancel_grace;
        let dialect = Arc::new(TrinoDialect::new(&server));
        Self {
            endpoint,
            calls: OwnedCalls::new(grace),
            settings,
            server,
            dialect,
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

    /// The catalog unqualified names resolve to, as the connect form set
    /// it.
    fn catalog(&self) -> Option<String> {
        self.endpoint.catalog().map(str::to_owned)
    }

    /// A deadline the driver keeps, since the statement endpoint has no
    /// timeout of its own.
    fn statement_bounded(&self, options: CallOptions) -> CallOptions {
        let bound = Instant::now() + self.settings.statement_timeout;
        let deadline = options.deadline().map_or(bound, |deadline| deadline.min(bound));
        CallOptions::new(Some(deadline), options.cancel().clone())
    }

    /// Run one read on a task that outlives the caller. A stop deletes the
    /// query on the coordinator.
    async fn read<T, W, Fut>(&self, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(Arc<TrinoClient>, Arc<TrinoStop>, Arc<TrinoDialect>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, DriverError>> + Send + 'static,
    {
        self.ensure_open()?;
        let client = self.endpoint.client();
        let stop = Arc::new(TrinoStop::new(client.clone()));
        let dialect = self.dialect.clone();
        let work_stop = stop.clone();
        let outcome = self
            .calls
            .run_read(
                options,
                HttpCall::new(),
                stop.clone(),
                move |call, _request| async move {
                    let result = work(client, work_stop, dialect).await;
                    (call, result)
                },
            )
            .await;
        self.settle(outcome).await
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
            other => other,
        })
    }
}

#[async_trait]
impl Connection for TrinoConnection {
    fn server_info(&self) -> &ServerInfo {
        &self.server
    }

    fn dialect(&self) -> Arc<dyn SqlDialect> {
        self.dialect.clone()
    }

    fn read_only(&self) -> bool {
        self.settings.read_only
    }

    fn default_database(&self) -> Option<&str> {
        self.endpoint.catalog()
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
        let Some(catalog) = self.catalog() else {
            self.ensure_open()?;
            return Ok(Vec::new());
        };
        self.read(
            self.statement_bounded(options),
            move |client, stop, dialect| async move { catalog::list_schemas(&client, &stop, &dialect, &catalog).await },
        )
        .await
    }

    async fn list_objects(&self, scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        let Some(catalog) = self.catalog() else {
            self.ensure_open()?;
            return Ok(Vec::new());
        };
        let scope = scope.clone();
        self.read(
            self.statement_bounded(options),
            move |client, stop, dialect| async move {
                catalog::list_objects(&client, &stop, &dialect, &catalog, &scope).await
            },
        )
        .await
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let catalog = self.catalog().ok_or_else(missing_catalog)?;
        let table = table.clone();
        self.read(
            self.statement_bounded(options),
            move |client, stop, dialect| async move {
                catalog::fetch_columns(&client, &stop, &dialect, &catalog, &table).await
            },
        )
        .await
    }

    async fn fetch_indexes(&self, _table: &TableRef, _options: CallOptions) -> Result<Vec<IndexInfo>, DriverError> {
        self.ensure_open()?;
        Ok(Vec::new())
    }

    async fn fetch_foreign_keys(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<Vec<ForeignKeyInfo>, DriverError> {
        self.ensure_open()?;
        Ok(Vec::new())
    }

    async fn fetch_outbound_foreign_keys(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<Vec<OutboundForeignKey>, DriverError> {
        self.ensure_open()?;
        Ok(Vec::new())
    }

    async fn fetch_inbound_foreign_keys(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<Vec<InboundForeignKey>, DriverError> {
        self.ensure_open()?;
        Ok(Vec::new())
    }

    async fn fetch_table_definition(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<TableDefinition, DriverError> {
        let catalog = self.catalog().ok_or_else(missing_catalog)?;
        let table = table.clone();
        self.read(
            self.statement_bounded(options),
            move |client, stop, dialect| async move {
                catalog::fetch_table_definition(&client, &stop, &dialect, &catalog, &table).await
            },
        )
        .await
    }

    async fn row_identity(&self, _table: &TableRef, _options: CallOptions) -> Result<RowIdentity, DriverError> {
        self.ensure_open()?;
        Ok(catalog::row_identity())
    }

    async fn table_estimate(&self, _table: &TableRef, _options: CallOptions) -> Result<TableEstimate, DriverError> {
        self.ensure_open()?;
        Ok(catalog::table_estimate())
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
            self.read(options, move |client, stop, dialect| async move {
                result_stream::stream_bound(&client, &stop, &*dialect, &statement, limit.get(), relay.as_mut()).await
            })
        })
        .await
    }

    async fn count_rows(&self, statement: &Statement, options: CallOptions) -> Result<u64, DriverError> {
        let statement = statement.clone();
        self.read(self.statement_bounded(options), move |client, stop, dialect| async move {
            result_stream::count(&client, &stop, &*dialect, &statement).await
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
        self.read(options, move |client, stop, dialect| async move {
            result_stream::stream_read(&client, &stop, &*dialect, &read, sink.as_mut()).await
        })
        .await
    }

    async fn write_batch(&self, batch: &WriteBatch, options: CallOptions) -> Result<WriteReport, DriverError> {
        self.ensure_open()?;
        write_batch::precheck(batch, self.settings.read_only)?;
        if batch.is_empty() {
            return Ok(WriteReport::default());
        }
        let ledger = Arc::new(WriteLedger::new(WriteAtomicity::StatementByStatement));
        let client = self.endpoint.client();
        let stop = Arc::new(TrinoStop::new(client.clone()));
        let plan = write_batch::WritePlan {
            batch: batch.clone(),
            ledger: ledger.clone(),
            client,
            dialect: self.dialect.clone(),
        };
        let work_stop = stop.clone();
        let outcome = self
            .calls
            .run_write(
                options,
                HttpCall::new(),
                stop.clone(),
                ledger,
                move |call, request| async move {
                    let result = write_batch::perform(&plan, &work_stop, &request).await;
                    (call, result)
                },
            )
            .await;
        self.settle(outcome).await
    }

    /// The coordinator keeps no record of a statement once it is over.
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
        Ok(TrinoEditorSession::open(
            self.endpoint.clone(),
            self.dialect.clone(),
            options,
            cancel,
        ))
    }

    async fn close(&self) -> Result<(), DriverError> {
        if !self.closed.swap(true, Ordering::SeqCst) {
            self.calls.shutdown().await;
        }
        Ok(())
    }
}

/// The sidebar asked for a table before a catalog was named.
fn missing_catalog() -> DriverError {
    DriverError::Protocol("no Trino catalog is set on the connection".to_owned())
}
