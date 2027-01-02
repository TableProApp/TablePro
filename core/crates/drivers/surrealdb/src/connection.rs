use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_core::ddl::{
    ColumnAttributes, ColumnDefinition, InboundForeignKey, OutboundForeignKey, PrimaryKeyConstraint, TableDefinition,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{
    IndexInfo, ObjectInfo, ObjectScope, RowCountEstimate, RowIdentity, SchemaInfo, TableEstimate, TableInfo, TableRef,
};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, ColumnInfo, CommitResolution, CommitToken, Connection, DriverError, EditorSession,
    EditorSessionOptions, EngineStop, ForeignKeyInfo, LinkState, LinkWatch, LossPhase, OwnedCalls, ReadOnlyRefusal,
    ReadStatement, ResultSink, RowLimit, ServerInfo, StopDelivery, StopReason, StreamSummary, TimeoutPhase,
    WorkspaceSettings, WriteAtomicity, WriteBatch, WriteLedger, WriteReport, bridged_sink,
};
use tablepro_net::http::{HttpCall, RequestStage};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::dialect::SurrealDialect;
use crate::editor_session::SurrealEditorSession;
use crate::endpoint::SurrealEndpoint;
use crate::rows::ID;
use crate::scope::Scope;
use crate::{catalog, execute, rows, stream_read, write_batch};

/// A workspace's link to one server. Every call runs on an HTTP request of
/// its own, on a task that outlives the caller.
pub(crate) struct SurrealConnection {
    endpoint: Arc<SurrealEndpoint>,
    calls: OwnedCalls,
    settings: WorkspaceSettings,
    server: ServerInfo,
    dialect: Arc<SurrealDialect>,
    link: LinkWatch,
    closed: AtomicBool,
}

/// The HTTP RPC carries no server-side stop, so a stop drops the request
/// and the server runs the statement to its own timeout
/// (`StatementStop::Abandon`).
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

fn stop_cause(reason: Option<StopReason>) -> DriverError {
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

impl SurrealConnection {
    pub(crate) fn new(endpoint: Arc<SurrealEndpoint>, settings: WorkspaceSettings, server: ServerInfo) -> Self {
        Self {
            calls: OwnedCalls::new(endpoint.liveness().cancel_grace),
            endpoint,
            settings,
            server,
            dialect: Arc::new(SurrealDialect),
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

    /// The scope a table reads in: its own database, else the connection's.
    fn scope_for(&self, table: &TableRef) -> Scope {
        let base = self.endpoint.scope();
        let database = table.schema.clone().or_else(|| base.database.clone());
        base.with_database(database)
    }

    /// The protocol has no statement timeout, so the workspace's is a
    /// deadline the driver keeps.
    fn statement_bounded(&self, options: CallOptions) -> CallOptions {
        let bound = Instant::now() + self.settings.statement_timeout;
        let deadline = options.deadline().map_or(bound, |deadline| deadline.min(bound));
        CallOptions::new(Some(deadline), options.cancel().clone())
    }

    /// Run one read on an HTTP request of its own. A stop drops it.
    async fn read<T, Fut>(
        &self,
        options: CallOptions,
        work: impl FnOnce() -> Fut + Send + 'static,
    ) -> Result<T, DriverError>
    where
        T: Send + 'static,
        Fut: Future<Output = Result<T, DriverError>> + Send + 'static,
    {
        self.ensure_open()?;
        let outcome = self
            .calls
            .run_read(
                options,
                HttpCall::new(),
                Arc::new(RequestStop),
                move |call, request| async move {
                    let result = tokio::select! {
                        biased;
                        result = work() => result,
                        () = request.requested() => Err(stop_cause(request.reason())),
                    };
                    (call, result)
                },
            )
            .await;
        self.settle(outcome).await
    }

    /// Decide whether a failed call means the link is gone: a request of
    /// its own answers within the cancel grace, or the route is dead.
    async fn settle<T>(&self, outcome: Result<T, DriverError>) -> Result<T, DriverError> {
        let error = match outcome {
            Ok(value) => return Ok(value),
            Err(error) => self.endpoint.explain(error).await,
        };
        if !suspects_link(&error) {
            return Err(error);
        }
        let checked = self.endpoint.check(self.endpoint.liveness().cancel_grace).await;
        let lost = checked.is_err_and(|failure| failure.means_link_lost());
        if lost {
            self.link.mark_lost();
            if let DriverError::Timeout { .. } = error {
                return Err(DriverError::ConnectionLost {
                    during: LossPhase::Statement,
                });
            }
        }
        Err(error)
    }
}

fn suspects_link(error: &DriverError) -> bool {
    error.suspects_link(tablepro_core::LoginTimeout::SaysNothing)
}

#[async_trait]
impl Connection for SurrealConnection {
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
        self.endpoint.scope().database.as_deref()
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

    /// The schemas are the databases of the connection's namespace.
    async fn list_schemas(&self, options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        let endpoint = self.endpoint.clone();
        let scope = endpoint.scope().clone();
        let current = scope.database.clone();
        self.read(self.statement_bounded(options), move || async move {
            catalog::list_databases(&endpoint, &scope, current.as_deref()).await
        })
        .await
    }

    async fn list_databases(&self, options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.list_schemas(options).await
    }

    async fn list_objects(&self, scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        let endpoint = self.endpoint.clone();
        let base = endpoint.scope().clone();
        let scope = scope.clone();
        self.read(self.statement_bounded(options), move || async move {
            let databases = match &scope {
                ObjectScope::DefaultSchema => vec![base.clone()],
                ObjectScope::Schema(name) => vec![base.with_database(Some(name.clone()))],
                ObjectScope::AllSchemas => catalog::list_databases(&endpoint, &base, None)
                    .await?
                    .into_iter()
                    .map(|schema| base.with_database(Some(schema.name)))
                    .collect(),
            };
            let mut objects = Vec::new();
            for database in databases {
                objects.extend(catalog::list_tables(&endpoint, &database).await?);
            }
            Ok(objects)
        })
        .await
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let endpoint = self.endpoint.clone();
        let scope = self.scope_for(table);
        let name = table.name.clone();
        self.read(self.statement_bounded(options), move || async move {
            catalog::fetch_columns(&endpoint, &scope, &name).await
        })
        .await
    }

    async fn fetch_indexes(&self, table: &TableRef, options: CallOptions) -> Result<Vec<IndexInfo>, DriverError> {
        let endpoint = self.endpoint.clone();
        let scope = self.scope_for(table);
        let name = table.name.clone();
        self.read(self.statement_bounded(options), move || async move {
            catalog::fetch_indexes(&endpoint, &scope, &name).await
        })
        .await
    }

    /// SurrealDB record links are not foreign keys.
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
        let endpoint = self.endpoint.clone();
        let scope = self.scope_for(table);
        let table = table.clone();
        self.read(self.statement_bounded(options), move || async move {
            let columns = catalog::fetch_columns(&endpoint, &scope, &table.name).await?;
            let indexes = catalog::fetch_indexes(&endpoint, &scope, &table.name).await?;
            Ok(TableDefinition {
                table,
                columns: columns
                    .into_iter()
                    .map(|info| ColumnDefinition::new(info, ColumnAttributes::default()))
                    .collect(),
                primary_key: Some(PrimaryKeyConstraint {
                    name: None,
                    columns: vec![ID.to_owned()],
                }),
                indexes,
                foreign_keys: Vec::new(),
                inbound_foreign_keys: Vec::new(),
                source: None,
                options: None,
                partitioning: None,
                unseen: Vec::new(),
            })
        })
        .await
    }

    /// Every record is named by its `id`.
    async fn row_identity(&self, _table: &TableRef, options: CallOptions) -> Result<RowIdentity, DriverError> {
        self.ensure_open()?;
        let _ = options;
        Ok(RowIdentity::UniqueKey {
            columns: vec![ID.to_owned()],
        })
    }

    /// SurrealDB keeps no cheap count, so the paginator gets no estimate.
    async fn table_estimate(&self, _table: &TableRef, options: CallOptions) -> Result<TableEstimate, DriverError> {
        self.ensure_open()?;
        let _ = options;
        Ok(TableEstimate {
            rows: RowCountEstimate::Unknown,
            heap_blocks: None,
        })
    }

    async fn table_info(&self, _table: &TableRef, _options: CallOptions) -> Result<TableInfo, DriverError> {
        self.ensure_open()?;
        Ok(TableInfo::default())
    }

    async fn stream_bound(
        &self,
        statement: &Statement,
        limit: RowLimit,
        sink: &mut dyn ResultSink,
        options: CallOptions,
    ) -> Result<(), DriverError> {
        let endpoint = self.endpoint.clone();
        let scope = self.endpoint.scope().clone();
        let statement = statement.clone();
        let options = self.statement_bounded(options);
        bridged_sink(sink, |mut relay| {
            self.read(options, move || async move {
                let result = execute::run_statement(&endpoint, &scope, &statement, RequestStage::Statement).await?;
                rows::emit(result, limit, relay.as_mut()).await
            })
        })
        .await
    }

    async fn count_rows(&self, statement: &Statement, options: CallOptions) -> Result<u64, DriverError> {
        let endpoint = self.endpoint.clone();
        let scope = self.endpoint.scope().clone();
        let statement = statement.clone();
        self.read(self.statement_bounded(options), move || async move {
            let result = execute::run_statement(&endpoint, &scope, &statement, RequestStage::Statement).await?;
            Ok(rows::count(&execute::as_value(&result)))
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
        let endpoint = self.endpoint.clone();
        let scope = self.endpoint.scope().clone();
        let read = read.clone();
        self.read(options, move || async move {
            stream_read::run(endpoint, scope, &read, sink.as_mut()).await
        })
        .await
    }

    async fn write_batch(&self, batch: &WriteBatch, options: CallOptions) -> Result<WriteReport, DriverError> {
        self.ensure_open()?;
        if self.settings.read_only {
            return Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard));
        }
        batch.precheck(self.settings.read_only)?;
        if batch.is_empty() {
            return Ok(WriteReport::default());
        }
        let endpoint = self.endpoint.clone();
        let scope = self.scope_for(&batch.table);
        let batch = batch.clone();
        let ledger = Arc::new(WriteLedger::new(WriteAtomicity::StatementByStatement));
        let recorded = ledger.clone();
        let options = self.statement_bounded(options);
        let outcome = self
            .calls
            .run_write(
                options,
                HttpCall::new(),
                Arc::new(RequestStop),
                ledger,
                move |call, request| async move {
                    let result = write_batch::run(endpoint, scope, &batch, &recorded, &request).await;
                    (call, result)
                },
            )
            .await;
        self.settle(outcome).await
    }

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
        let session = SurrealEditorSession::open(
            self.endpoint.clone(),
            self.endpoint.scope().clone(),
            self.settings.read_only,
            options,
            cancel,
        )
        .await?;
        Ok(session)
    }

    async fn close(&self) -> Result<(), DriverError> {
        if !self.closed.swap(true, Ordering::SeqCst) {
            self.calls.shutdown().await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_maps_to_its_cause() {
        assert!(matches!(
            stop_cause(Some(StopReason::Cancelled)),
            DriverError::Cancelled
        ));
        assert!(matches!(
            stop_cause(Some(StopReason::DeadlineElapsed)),
            DriverError::Timeout { .. }
        ));
    }

    #[test]
    fn a_cancel_does_not_suspect_the_link() {
        assert!(!suspects_link(&DriverError::Cancelled));
        assert!(suspects_link(&DriverError::ConnectionLost {
            during: LossPhase::Statement
        }));
    }
}
