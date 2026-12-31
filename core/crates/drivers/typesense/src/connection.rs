use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::column::ColumnInfo;
use tablepro_core::ddl::{InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{
    IndexInfo, ObjectInfo, ObjectScope, RowIdentity, SchemaInfo, TableEstimate, TableInfo, TableRef,
};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, CommitResolution, CommitToken, Connection, DriverError, EditorSession, EditorSessionOptions,
    ForeignKeyInfo, LinkState, LinkWatch, LossPhase, ReadStatement, ResultSink, RowLimit, ServerInfo, StreamSummary,
    TimeoutPhase, WorkspaceSettings, WriteBatch, WriteReport,
};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::catalog;
use crate::dialect::TypesenseDialect;
use crate::editor_session::TypesenseEditorSession;
use crate::endpoint::TypesenseEndpoint;
use crate::write_batch;

/// A workspace's link to one server. Typesense keeps no state on a
/// connection: hyper holds the pool, and every request is signed with the
/// same key, so the sidebar, the grid and saves share the one client.
pub(crate) struct TypesenseConnection {
    endpoint: Arc<TypesenseEndpoint>,
    settings: WorkspaceSettings,
    server: ServerInfo,
    dialect: Arc<TypesenseDialect>,
    link: LinkWatch,
    closed: AtomicBool,
}

impl TypesenseConnection {
    pub(crate) fn new(endpoint: Arc<TypesenseEndpoint>, settings: WorkspaceSettings, server: ServerInfo) -> Self {
        Self {
            endpoint,
            settings,
            server,
            dialect: Arc::new(TypesenseDialect),
            link: LinkWatch::new(),
            closed: AtomicBool::new(false),
        }
    }

    pub(crate) fn endpoint(&self) -> &Arc<TypesenseEndpoint> {
        &self.endpoint
    }

    pub(crate) fn read_only_setting(&self) -> bool {
        self.settings.read_only
    }

    fn ensure_open(&self) -> Result<(), DriverError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            });
        }
        Ok(())
    }

    /// Run one request under the call's deadline and cancel. A dropped
    /// caller or a timeout abandons the request: there is no server-side
    /// stop (`StatementStop::Abandon`), so nothing is left for it to hit.
    ///
    /// GAP (follow-up, driver-local): the contract asks every call to run
    /// in `OwnedCalls` on a task the connection owns. For an abandon-stop
    /// engine that only changes who drops the request; it is wired on the
    /// group branch once the crate builds.
    async fn run<T>(
        &self,
        options: CallOptions,
        work: impl Future<Output = Result<T, DriverError>>,
    ) -> Result<T, DriverError> {
        self.ensure_open()?;
        let bound = bound_of(options.deadline(), self.settings.statement_timeout);
        let outcome = tokio::select! {
            () = options.cancel().cancelled() => Err(DriverError::Cancelled),
            answered = tokio::time::timeout(bound, work) => answered.unwrap_or(Err(DriverError::Timeout {
                phase: TimeoutPhase::Statement,
                server_cancelled: false,
            })),
        };
        match outcome {
            Ok(value) => Ok(value),
            Err(error) => {
                let explained = self.endpoint.explain(error).await;
                if explained.means_link_lost() {
                    self.link.mark_lost();
                }
                Err(explained)
            }
        }
    }
}

#[async_trait]
impl Connection for TypesenseConnection {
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
            checked = self.endpoint.check(bound) => checked,
        };
        if let Err(error) = &outcome
            && error.means_link_lost()
        {
            self.link.mark_lost();
        }
        outcome
    }

    /// Typesense has one flat namespace, shown as a single default schema.
    async fn list_schemas(&self, _options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.ensure_open()?;
        Ok(catalog::schemas())
    }

    async fn list_objects(&self, _scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        let endpoint = self.endpoint.clone();
        self.run(options, async move {
            let collections = endpoint.api().collections().await?;
            Ok(catalog::objects(&collections))
        })
        .await
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let (endpoint, name) = (self.endpoint.clone(), table.name.clone());
        self.run(options, async move {
            let collection = endpoint.api().collection(&name).await?;
            Ok(catalog::columns(&collection))
        })
        .await
    }

    /// The only index Typesense keeps is the document key.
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
        let (endpoint, name, table) = (self.endpoint.clone(), table.name.clone(), table.clone());
        self.run(options, async move {
            let collection = endpoint.api().collection(&name).await?;
            Ok(catalog::table_definition(table, &collection))
        })
        .await
    }

    async fn row_identity(&self, _table: &TableRef, options: CallOptions) -> Result<RowIdentity, DriverError> {
        let _ = options;
        self.ensure_open()?;
        Ok(catalog::row_identity())
    }

    async fn table_estimate(&self, table: &TableRef, options: CallOptions) -> Result<TableEstimate, DriverError> {
        let (endpoint, name) = (self.endpoint.clone(), table.name.clone());
        self.run(options, async move {
            let collection = endpoint.api().collection(&name).await?;
            Ok(catalog::estimate(&collection))
        })
        .await
    }

    async fn table_info(&self, table: &TableRef, options: CallOptions) -> Result<TableInfo, DriverError> {
        let (endpoint, name) = (self.endpoint.clone(), table.name.clone());
        self.run(options, async move {
            let collection = endpoint.api().collection(&name).await?;
            Ok(catalog::table_info(&collection))
        })
        .await
    }

    /// GAP (core, shared-file): a collection's page is a search the core
    /// document path builds for this grammar. That path is written for
    /// `SqlGrammar::Mongo` only, so the generated `Statement` reaching
    /// here is SQL text Typesense cannot run. The lead adds a Typesense
    /// REST builder to `tablepro_core::document`; until then a browse is
    /// refused rather than sent wrong.
    async fn stream_bound(
        &self,
        _statement: &Statement,
        _limit: RowLimit,
        _sink: &mut dyn ResultSink,
        _options: CallOptions,
    ) -> Result<(), DriverError> {
        self.ensure_open()?;
        Err(crate::write_batch::document_path_missing())
    }

    async fn count_rows(&self, _statement: &Statement, _options: CallOptions) -> Result<u64, DriverError> {
        self.ensure_open()?;
        Err(crate::write_batch::document_path_missing())
    }

    /// GAP (core, shared-file): an export is a `/documents/export` stream,
    /// built by the same core document path as a page. See `stream_bound`.
    async fn stream_read(
        &self,
        _read: &ReadStatement,
        _sink: Box<dyn ResultSink>,
        _options: CallOptions,
    ) -> Result<StreamSummary, DriverError> {
        self.ensure_open()?;
        Err(crate::write_batch::document_path_missing())
    }

    async fn write_batch(&self, batch: &WriteBatch, options: CallOptions) -> Result<WriteReport, DriverError> {
        self.ensure_open()?;
        // The read-only refusal is the driver's own and does not wait on
        // the core document path, so it is checked before anything else.
        write_batch::precheck(batch, self.settings.read_only)?;
        let _ = options;
        Err(crate::write_batch::document_path_missing())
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
        let session =
            TypesenseEditorSession::open(self.endpoint.clone(), self.settings.read_only, options, cancel).await?;
        Ok(session)
    }

    async fn close(&self) -> Result<(), DriverError> {
        self.closed.store(true, Ordering::SeqCst);
        // hyper's pool closes its idle connections on drop; there is no
        // server session to end.
        Ok(())
    }
}

/// The time a call has: the deadline where one is set, else the
/// workspace's statement timeout.
fn bound_of(deadline: Option<Instant>, statement_timeout: Duration) -> Duration {
    match deadline {
        Some(deadline) => deadline.saturating_duration_since(Instant::now()),
        None => statement_timeout,
    }
}
