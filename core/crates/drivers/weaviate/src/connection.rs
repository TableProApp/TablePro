use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::column::ColumnInfo;
use tablepro_core::ddl::{
    ColumnAttributes, ColumnDefinition, InboundForeignKey, OutboundForeignKey, PrimaryKeyConstraint, TableDefinition,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{IndexInfo, ObjectInfo, ObjectScope, RowIdentity, SchemaInfo, TableEstimate, TableRef};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, CommitResolution, CommitToken, Connection, DriverError, EditorSession, EditorSessionOptions,
    ForeignKeyInfo, LinkState, LinkWatch, LossPhase, OwnedCalls, ReadStatement, ResultSink, RowLimit, ServerInfo,
    StreamSummary, TimeoutPhase, WorkspaceSettings, WriteBatch, WriteReport, deadline_elapsed,
};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::catalog;
use crate::dialect::WeaviateDialect;
use crate::editor_session::WeaviateEditorSession;
use crate::endpoint::WeaviateEndpoint;
use crate::object::{self, ID_COLUMN};

/// The table-tab grid and saves build their statements through
/// `tablepro_core::document`, which writes mongosh. Until core gains a
/// Weaviate arm (a `SqlGrammar::Weaviate` and its builders), the driver
/// cannot run those against Weaviate, so the grid points at the editor.
fn grid_awaits_core() -> DriverError {
    DriverError::Protocol(
        "Weaviate collection rows are read and saved through the editor until the core Weaviate query path lands"
            .to_owned(),
    )
}

/// A workspace's link to one Weaviate cluster. HTTP keeps no state
/// between requests, so there is no pool to serve: each call opens or
/// reuses a hyper connection and a stop abandons its request.
pub(crate) struct WeaviateConnection {
    endpoint: Arc<WeaviateEndpoint>,
    calls: OwnedCalls,
    settings: WorkspaceSettings,
    server: ServerInfo,
    dialect: Arc<WeaviateDialect>,
    link: LinkWatch,
    closed: AtomicBool,
}

impl WeaviateConnection {
    pub(crate) fn new(endpoint: Arc<WeaviateEndpoint>, settings: WorkspaceSettings, server: ServerInfo) -> Self {
        let grace = endpoint.liveness().cancel_grace;
        Self {
            endpoint,
            calls: OwnedCalls::new(grace),
            settings,
            server,
            dialect: Arc::new(WeaviateDialect),
            link: LinkWatch::new(),
            closed: AtomicBool::new(false),
        }
    }

    fn ensure_open(&self) -> Result<(), DriverError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            });
        }
        Ok(())
    }

    /// Run one read bounded by the call's deadline and cancel. A dropped
    /// caller or a cancel abandons the HTTP request, which is all the
    /// engine's stop can do.
    async fn bounded<T, F>(&self, options: CallOptions, work: F) -> Result<T, DriverError>
    where
        T: Send,
        F: Future<Output = Result<T, DriverError>> + Send,
    {
        self.ensure_open()?;
        let deadline = options.deadline();
        let result = tokio::select! {
            () = options.cancel().cancelled() => Err(DriverError::Cancelled),
            () = deadline_elapsed(deadline) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Statement,
                server_cancelled: false,
            }),
            outcome = work => outcome,
        };
        self.settle(result).await
    }

    /// Mark the link lost only when a probe of its own cannot answer.
    async fn settle<T>(&self, outcome: Result<T, DriverError>) -> Result<T, DriverError> {
        let error = match outcome {
            Ok(value) => return Ok(value),
            Err(error) => self.endpoint.explain(error).await,
        };
        if !error.means_link_lost() {
            return Err(error);
        }
        if self
            .endpoint
            .check(self.endpoint.liveness().cancel_grace)
            .await
            .is_err_and(|failure| failure.means_link_lost())
        {
            self.link.mark_lost();
        }
        Err(error)
    }

    async fn check(&self, bound: Duration) -> Result<(), DriverError> {
        self.endpoint.check(bound).await
    }
}

#[async_trait]
impl Connection for WeaviateConnection {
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
        let deadline = options
            .deadline()
            .unwrap_or_else(|| Instant::now() + self.endpoint.liveness().probe_timeout);
        let bound = deadline.saturating_duration_since(Instant::now());
        let outcome = tokio::select! {
            () = options.cancel().cancelled() => Err(DriverError::Cancelled),
            outcome = self.check(bound) => outcome,
        };
        if let Err(error) = &outcome
            && error.means_link_lost()
        {
            self.link.mark_lost();
        }
        outcome
    }

    async fn list_schemas(&self, _options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.ensure_open()?;
        Ok(catalog::databases())
    }

    async fn list_databases(&self, _options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.ensure_open()?;
        Ok(catalog::databases())
    }

    async fn list_objects(&self, _scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        self.bounded(options, catalog::collections(self.endpoint.client()))
            .await
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let name = table.name.clone();
        self.bounded(options, async move {
            let class = object::class_named(self.endpoint.client(), &name)
                .await?
                .ok_or_else(|| DriverError::server(format!("no class named {name}")))?;
            Ok(catalog::columns(&class))
        })
        .await
    }

    /// Weaviate indexes its properties without naming the indexes the way
    /// a table engine does, and the object `id` is the key, which the
    /// columns already show.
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
        let (name, table) = (table.name.clone(), table.clone());
        self.bounded(options, async move {
            let class = object::class_named(self.endpoint.client(), &name)
                .await?
                .ok_or_else(|| DriverError::server(format!("no class named {name}")))?;
            let columns: Vec<ColumnDefinition> = catalog::columns(&class)
                .into_iter()
                .map(|info| ColumnDefinition::new(info, ColumnAttributes::default()))
                .collect();
            Ok(TableDefinition {
                table,
                columns,
                primary_key: Some(PrimaryKeyConstraint {
                    name: None,
                    columns: vec![ID_COLUMN.to_owned()],
                }),
                indexes: Vec::new(),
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

    /// An object is named by its `id`.
    async fn row_identity(&self, _table: &TableRef, _options: CallOptions) -> Result<RowIdentity, DriverError> {
        self.ensure_open()?;
        Ok(RowIdentity::UniqueKey {
            columns: vec![ID_COLUMN.to_owned()],
        })
    }

    async fn table_estimate(&self, table: &TableRef, options: CallOptions) -> Result<TableEstimate, DriverError> {
        let name = table.name.clone();
        self.bounded(options, async move {
            catalog::estimate(self.endpoint.client(), &name).await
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
        Err(grid_awaits_core())
    }

    async fn count_rows(&self, _statement: &Statement, _options: CallOptions) -> Result<u64, DriverError> {
        self.ensure_open()?;
        Err(grid_awaits_core())
    }

    async fn stream_read(
        &self,
        _read: &ReadStatement,
        _sink: Box<dyn ResultSink>,
        _options: CallOptions,
    ) -> Result<StreamSummary, DriverError> {
        self.ensure_open()?;
        Err(grid_awaits_core())
    }

    async fn write_batch(&self, _batch: &WriteBatch, _options: CallOptions) -> Result<WriteReport, DriverError> {
        self.ensure_open()?;
        Err(grid_awaits_core())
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
        _cancel: CancellationToken,
    ) -> Result<Arc<dyn EditorSession>, DriverError> {
        self.ensure_open()?;
        Ok(WeaviateEditorSession::open(
            self.endpoint.clone(),
            self.settings.read_only,
            options,
        ))
    }

    async fn close(&self) -> Result<(), DriverError> {
        if self.closed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        self.calls.shutdown().await;
        Ok(())
    }
}
