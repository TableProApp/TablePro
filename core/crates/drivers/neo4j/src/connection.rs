use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_core::column::ColumnInfo;
use tablepro_core::ddl::{InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{IndexInfo, ObjectInfo, ObjectScope, RowIdentity, SchemaInfo, TableEstimate, TableRef};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, CommitResolution, CommitToken, Connection, DriverError, EditorSession, EditorSessionOptions,
    ForeignKeyInfo, LinkState, LinkWatch, LossPhase, OwnedCalls, ReadStatement, ResultSink, RowLimit, ServerInfo,
    StreamSummary, UnsupportedFeature, WorkspaceSettings, WriteBatch, WriteReport,
};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::dialect::CypherDialect;
use crate::editor_session::Neo4jEditorSession;
use crate::endpoint::Neo4jEndpoint;

/// A workspace's link to one Neo4j server.
pub(crate) struct Neo4jConnection {
    endpoint: Arc<Neo4jEndpoint>,
    calls: OwnedCalls,
    settings: WorkspaceSettings,
    server: ServerInfo,
    dialect: Arc<CypherDialect>,
    link: LinkWatch,
    closed: AtomicBool,
}

// The graph catalog that would list node labels and relationship types, and
// page a label in the table tab, needs a graph model in the core. Until it
// lands these read as no tables, the way a key-value engine's do.
fn no_tables<T>() -> Result<T, DriverError> {
    Err(DriverError::Unsupported {
        feature: UnsupportedFeature::Tables,
    })
}

impl Neo4jConnection {
    pub(crate) fn new(endpoint: Arc<Neo4jEndpoint>, settings: WorkspaceSettings, server: ServerInfo) -> Self {
        let grace = endpoint.liveness().cancel_grace;
        Self {
            endpoint,
            calls: OwnedCalls::new(grace),
            settings,
            server,
            dialect: Arc::new(CypherDialect),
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
}

#[async_trait]
impl Connection for Neo4jConnection {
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
            outcome = self.endpoint.probe(bound) => outcome,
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
        Ok(Vec::new())
    }

    async fn list_objects(&self, _scope: &ObjectScope, _options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        self.ensure_open()?;
        Ok(Vec::new())
    }

    async fn fetch_columns(&self, _table: &TableRef, _options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        no_tables()
    }

    async fn fetch_indexes(&self, _table: &TableRef, _options: CallOptions) -> Result<Vec<IndexInfo>, DriverError> {
        no_tables()
    }

    async fn fetch_foreign_keys(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<Vec<ForeignKeyInfo>, DriverError> {
        no_tables()
    }

    async fn fetch_outbound_foreign_keys(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<Vec<OutboundForeignKey>, DriverError> {
        no_tables()
    }

    async fn fetch_inbound_foreign_keys(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<Vec<InboundForeignKey>, DriverError> {
        no_tables()
    }

    async fn fetch_table_definition(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<TableDefinition, DriverError> {
        no_tables()
    }

    async fn row_identity(&self, _table: &TableRef, _options: CallOptions) -> Result<RowIdentity, DriverError> {
        no_tables()
    }

    async fn table_estimate(&self, _table: &TableRef, _options: CallOptions) -> Result<TableEstimate, DriverError> {
        no_tables()
    }

    // The generated Cypher read lands with the graph catalog model: a
    // label's page is `MATCH (n:Label) RETURN n ... LIMIT`, kept to the
    // row limit with one row read past it to know the result was cut.
    async fn stream_bound(
        &self,
        _statement: &Statement,
        _limit: RowLimit,
        _sink: &mut dyn ResultSink,
        _options: CallOptions,
    ) -> Result<(), DriverError> {
        no_tables()
    }

    async fn count_rows(&self, _statement: &Statement, _options: CallOptions) -> Result<u64, DriverError> {
        no_tables()
    }

    async fn stream_read(
        &self,
        _read: &ReadStatement,
        _sink: Box<dyn ResultSink>,
        _options: CallOptions,
    ) -> Result<StreamSummary, DriverError> {
        no_tables()
    }

    async fn write_batch(&self, _batch: &WriteBatch, _options: CallOptions) -> Result<WriteReport, DriverError> {
        no_tables()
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
        Neo4jEditorSession::open(self.endpoint.clone(), self.settings.read_only, options, cancel).await
    }

    async fn close(&self) -> Result<(), DriverError> {
        if self.closed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        self.calls.shutdown().await;
        Ok(())
    }
}
