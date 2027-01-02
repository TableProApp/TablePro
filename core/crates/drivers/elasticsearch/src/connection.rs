use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_core::ddl::{
    ColumnAttributes, ColumnDefinition, InboundForeignKey, OutboundForeignKey, PrimaryKeyConstraint, TableDefinition,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{
    IndexInfo, IndexKey, ObjectInfo, ObjectScope, RowIdentity, SchemaInfo, TableEstimate, TableInfo, TableRef,
};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, ColumnInfo, CommitResolution, CommitToken, Connection, DriverError, EditorSession,
    EditorSessionOptions, EngineStop, ForeignKeyInfo, LinkState, LinkWatch, LoginTimeout, LossPhase, OwnedCalls,
    ReadOnlyRefusal, ReadStatement, ResultSink, RowLimit, ServerInfo, StopDelivery, StreamSummary, WorkspaceSettings,
    WriteBatch, WriteReport,
};
use tablepro_net::http::HttpCall;
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::catalog::{Catalog, DEFAULT_SCHEMA, ID_COLUMN};
use crate::dialect::ElasticsearchDialect;
use crate::editor_session::ElasticsearchEditorSession;
use crate::endpoint::ElasticsearchEndpoint;

/// Dropping the request is the stop: Elasticsearch cancels the search task
/// when its HTTP channel closes. Nothing else goes out, so nothing arrives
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

/// A workspace's link to one cluster. Each call runs on a task of its own,
/// over whichever pooled HTTP connection is free.
pub(crate) struct ElasticsearchConnection {
    endpoint: Arc<ElasticsearchEndpoint>,
    calls: OwnedCalls,
    settings: WorkspaceSettings,
    server: ServerInfo,
    dialect: Arc<ElasticsearchDialect>,
    link: LinkWatch,
    closed: AtomicBool,
}

impl ElasticsearchConnection {
    pub(crate) fn new(endpoint: Arc<ElasticsearchEndpoint>, settings: WorkspaceSettings, server: ServerInfo) -> Self {
        Self {
            calls: OwnedCalls::new(endpoint.liveness().cancel_grace),
            endpoint,
            settings,
            server,
            dialect: Arc::new(ElasticsearchDialect),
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

    /// A deadline the driver keeps, since the REST API has no statement
    /// timeout of its own.
    fn statement_bounded(&self, options: CallOptions) -> CallOptions {
        let bound = Instant::now() + self.settings.statement_timeout;
        let deadline = options.deadline().map_or(bound, |deadline| deadline.min(bound));
        CallOptions::new(Some(deadline), options.cancel().clone())
    }

    /// Run one catalogue read on a task that outlives the caller. A stop
    /// drops the request.
    async fn read<T, W, Fut>(&self, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(Arc<ElasticsearchEndpoint>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, DriverError>> + Send + 'static,
    {
        self.ensure_open()?;
        let endpoint = self.endpoint.clone();
        let outcome = self
            .calls
            .run_read(
                self.statement_bounded(options),
                HttpCall::new(),
                Arc::new(RequestStop),
                move |call, request| async move {
                    let result = tokio::select! {
                        biased;
                        result = work(endpoint) => result,
                        () = request.requested() => Err(DriverError::Cancelled),
                    };
                    (call, result)
                },
            )
            .await;
        self.settle(outcome).await
    }

    /// Decide whether a failed call means the link itself is gone: a
    /// request of its own answers within the cancel grace, or the route is
    /// dead.
    async fn settle<T>(&self, outcome: Result<T, DriverError>) -> Result<T, DriverError> {
        let error = match outcome {
            Ok(value) => return Ok(value),
            Err(error) => self.endpoint.explain(error).await,
        };
        if !error.suspects_link(LoginTimeout::SaysNothing) {
            return Err(error);
        }
        let lost = self
            .endpoint
            .check(self.endpoint.liveness().cancel_grace)
            .await
            .is_err_and(|failure| failure.means_link_lost());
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

/// The grid read, filter and write of an index run through the Query DSL
/// layer that belongs in `tablepro-core`, so that core builds the
/// `_search` and `_bulk` requests and binds every value, as it builds
/// mongosh for MongoDB. Until that layer lands these report that they are
/// not wired yet; see `core/docs/drivers/elasticsearch.md`.
fn pending_query_layer(what: &str) -> DriverError {
    DriverError::Protocol(format!(
        "the Elasticsearch Query DSL layer for {what} is not wired into tablepro-core yet"
    ))
}

#[async_trait]
impl Connection for ElasticsearchConnection {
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
        Some(DEFAULT_SCHEMA)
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

    async fn list_databases(&self, options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.list_schemas(options).await
    }

    /// Elasticsearch has one logical database.
    async fn list_schemas(&self, _options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.ensure_open()?;
        Ok(Catalog {
            endpoint: &self.endpoint,
        }
        .schemas())
    }

    async fn list_objects(&self, _scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        self.read(options, |endpoint| async move {
            Catalog { endpoint: &endpoint }.indices().await
        })
        .await
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let index = table.name.clone();
        self.read(options, move |endpoint| async move {
            Catalog { endpoint: &endpoint }.columns(&index).await
        })
        .await
    }

    /// Only `_id`, which names one document.
    async fn fetch_indexes(&self, _table: &TableRef, options: CallOptions) -> Result<Vec<IndexInfo>, DriverError> {
        self.ensure_open()?;
        let _ = options;
        Ok(vec![id_index()])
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
        let (index, table) = (table.name.clone(), table.clone());
        self.read(options, move |endpoint| async move {
            let columns = Catalog { endpoint: &endpoint }.columns(&index).await?;
            Ok(TableDefinition {
                table,
                columns: columns
                    .into_iter()
                    .map(|info| ColumnDefinition::new(info, ColumnAttributes::default()))
                    .collect(),
                primary_key: Some(PrimaryKeyConstraint {
                    name: Some("_id".to_owned()),
                    columns: vec![ID_COLUMN.to_owned()],
                }),
                indexes: vec![id_index()],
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

    /// A document is named by its `_id`.
    async fn row_identity(&self, _table: &TableRef, _options: CallOptions) -> Result<RowIdentity, DriverError> {
        self.ensure_open()?;
        Ok(RowIdentity::UniqueKey {
            columns: vec![ID_COLUMN.to_owned()],
        })
    }

    async fn table_estimate(&self, table: &TableRef, options: CallOptions) -> Result<TableEstimate, DriverError> {
        let index = table.name.clone();
        self.read(options, move |endpoint| async move {
            Catalog { endpoint: &endpoint }.estimate(&index).await
        })
        .await
    }

    async fn table_info(&self, table: &TableRef, options: CallOptions) -> Result<TableInfo, DriverError> {
        let index = table.name.clone();
        self.read(options, move |endpoint| async move {
            Catalog { endpoint: &endpoint }.table_info(&index).await
        })
        .await
    }

    async fn stream_bound(
        &self,
        _statement: &Statement,
        _limit: RowLimit,
        _sink: &mut dyn ResultSink,
        _options: CallOptions,
    ) -> Result<(), DriverError> {
        self.ensure_open()?;
        Err(pending_query_layer("a page"))
    }

    async fn count_rows(&self, _statement: &Statement, _options: CallOptions) -> Result<u64, DriverError> {
        self.ensure_open()?;
        Err(pending_query_layer("a count"))
    }

    async fn stream_read(
        &self,
        _read: &ReadStatement,
        _sink: Box<dyn ResultSink>,
        _options: CallOptions,
    ) -> Result<StreamSummary, DriverError> {
        self.ensure_open()?;
        Err(pending_query_layer("an export"))
    }

    async fn write_batch(&self, _batch: &WriteBatch, _options: CallOptions) -> Result<WriteReport, DriverError> {
        self.ensure_open()?;
        if self.settings.read_only {
            return Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard));
        }
        Err(pending_query_layer("a save"))
    }

    /// The cluster keeps no record a client could resolve a write by.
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
            ElasticsearchEditorSession::open(self.endpoint.clone(), self.settings.read_only, options, cancel).await?;
        Ok(session)
    }

    async fn close(&self) -> Result<(), DriverError> {
        if !self.closed.swap(true, Ordering::SeqCst) {
            self.calls.shutdown().await;
        }
        Ok(())
    }
}

fn id_index() -> IndexInfo {
    IndexInfo {
        name: "_id".to_owned(),
        schema: None,
        keys: vec![IndexKey::Column {
            name: ID_COLUMN.to_owned(),
            descending: false,
        }],
        unique: true,
        primary: true,
        predicate: None,
        definition: None,
        constraint: None,
    }
}
