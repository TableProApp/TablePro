use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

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
    StopRequest, StreamSummary, WorkspaceSettings, WriteAtomicity, WriteBatch, WriteLedger, WriteReport,
    send_query_result,
};
use tablepro_net::http::HttpCall;
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::catalog;
use crate::console::{self, Request};
use crate::dialect::QdrantDialect;
use crate::editor_session::QdrantEditorSession;
use crate::endpoint::QdrantEndpoint;
use crate::reads;
use crate::rest::http_stop;
use crate::write;

/// A workspace's link to one Qdrant server: hyper's pool behind the
/// sidebar, the grid and every save. Qdrant keeps nothing between
/// requests, so the link is live until the workspace closes it or a
/// request's transport is found gone.
pub(crate) struct QdrantConnection {
    endpoint: Arc<QdrantEndpoint>,
    calls: OwnedCalls,
    settings: WorkspaceSettings,
    server: ServerInfo,
    dialect: Arc<QdrantDialect>,
    link: LinkWatch,
    closed: AtomicBool,
}

impl QdrantConnection {
    pub(crate) fn new(endpoint: Arc<QdrantEndpoint>, settings: WorkspaceSettings, server: ServerInfo) -> Self {
        let grace = endpoint.liveness().cancel_grace;
        Self {
            endpoint,
            calls: OwnedCalls::new(grace),
            settings,
            server,
            dialect: Arc::new(QdrantDialect),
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

    /// Run one request on a task that outlives the caller: a dropped
    /// caller drops the request, which closes its connection.
    async fn read<T, W, Fut>(&self, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(Arc<QdrantEndpoint>, StopRequest) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, DriverError>> + Send + 'static,
    {
        self.ensure_open()?;
        let endpoint = self.endpoint.clone();
        let outcome = self
            .calls
            .run_read(options, HttpCall::new(), http_stop(), move |call, request| async move {
                let result = work(endpoint, request).await;
                (call, result)
            })
            .await;
        self.settle(outcome).await
    }

    /// Decide whether a failed call means the link itself is gone: a
    /// transport failure is checked against a fresh readiness request
    /// within the cancel grace, so a dead route is reported, a one-off
    /// server error is not.
    async fn settle<T>(&self, outcome: Result<T, DriverError>) -> Result<T, DriverError> {
        let error = match outcome {
            Ok(value) => return Ok(value),
            Err(error) => self.endpoint.explain(error).await,
        };
        if !error.means_link_lost() {
            return Err(error);
        }
        let grace = self.endpoint.liveness().cancel_grace;
        if self
            .endpoint
            .check(grace)
            .await
            .is_err_and(|failure| failure.means_link_lost())
        {
            self.link.mark_lost();
        }
        Err(error)
    }

    fn request(sql: &str) -> Result<Request, DriverError> {
        console::parse(sql).ok_or_else(|| {
            DriverError::Protocol(
                "expected a Qdrant REST request such as POST /collections/<c>/points/scroll".to_owned(),
            )
        })
    }

    fn collection(request: &Request) -> Result<String, DriverError> {
        request
            .collection()
            .ok_or_else(|| DriverError::Protocol("the request names no collection".to_owned()))
    }
}

#[async_trait]
impl Connection for QdrantConnection {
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

    /// A fresh request: HTTP has no pool slot to wait for, so a busy
    /// workspace never holds the probe up.
    async fn probe(&self, options: CallOptions) -> Result<(), DriverError> {
        self.ensure_open()?;
        let deadline = options
            .deadline()
            .unwrap_or_else(|| Instant::now() + self.endpoint.probe_timeout());
        let bound = deadline.saturating_duration_since(Instant::now());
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

    async fn list_schemas(&self, _options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.ensure_open()?;
        Ok(catalog::schemas())
    }

    async fn list_objects(&self, _scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        self.read(options, |endpoint, stop| async move {
            catalog::collections(endpoint.http(), &stop).await
        })
        .await
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let collection = table.name.clone();
        self.read(options, move |endpoint, stop| async move {
            catalog::columns(endpoint.http(), &collection, &stop).await
        })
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

    /// Qdrant edits no structure, so the definition is the sampled
    /// columns with the point id as the key and nothing else.
    async fn fetch_table_definition(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<TableDefinition, DriverError> {
        let (collection, table) = (table.name.clone(), table.clone());
        self.read(options, move |endpoint, stop| async move {
            let columns = catalog::columns(endpoint.http(), &collection, &stop).await?;
            Ok(TableDefinition {
                table,
                columns: columns
                    .into_iter()
                    .map(|info| ColumnDefinition::new(info, ColumnAttributes::default()))
                    .collect(),
                primary_key: Some(PrimaryKeyConstraint {
                    name: None,
                    columns: vec![crate::point::ID_COLUMN.to_owned()],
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

    /// A point is named by its id, which is unique and immutable.
    async fn row_identity(&self, _table: &TableRef, _options: CallOptions) -> Result<RowIdentity, DriverError> {
        self.ensure_open()?;
        Ok(RowIdentity::UniqueKey {
            columns: vec![crate::point::ID_COLUMN.to_owned()],
        })
    }

    async fn table_estimate(&self, table: &TableRef, options: CallOptions) -> Result<TableEstimate, DriverError> {
        let collection = table.name.clone();
        self.read(options, move |endpoint, stop| async move {
            catalog::estimate(endpoint.http(), &collection, &stop).await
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
        let request = Self::request(statement.sql())?;
        let result = self
            .read(options, move |endpoint, stop| async move {
                reads::execute(endpoint.http(), &request, Some(limit), &stop).await
            })
            .await?;
        send_query_result(result, sink).await
    }

    async fn count_rows(&self, statement: &Statement, options: CallOptions) -> Result<u64, DriverError> {
        let request = Self::request(statement.sql())?;
        let collection = Self::collection(&request)?;
        self.read(options, move |endpoint, stop| async move {
            reads::count(endpoint.http(), &collection, &stop).await
        })
        .await
    }

    /// An export runs on a task of its own, so a long one holds up
    /// nothing else; it pages the whole collection.
    async fn stream_read(
        &self,
        read: &ReadStatement,
        sink: Box<dyn ResultSink>,
        options: CallOptions,
    ) -> Result<StreamSummary, DriverError> {
        let sql = match read {
            ReadStatement::Generated(statement) => statement.sql().to_owned(),
            ReadStatement::User(user) => user.as_str().to_owned(),
        };
        let request = Self::request(&sql)?;
        let collection = Self::collection(&request)?;
        self.ensure_open()?;
        let endpoint = self.endpoint.clone();
        let outcome = self
            .calls
            .run_read(options, HttpCall::new(), http_stop(), move |call, request| async move {
                let result = reads::export(endpoint.http(), &collection, sink, &request).await;
                (call, result)
            })
            .await;
        self.settle(outcome).await
    }

    async fn write_batch(&self, batch: &WriteBatch, options: CallOptions) -> Result<WriteReport, DriverError> {
        self.ensure_open()?;
        batch.precheck(self.settings.read_only)?;
        let steps = write::plan(batch)?;
        if steps.is_empty() {
            return Ok(WriteReport::default());
        }
        let ledger = Arc::new(WriteLedger::new(WriteAtomicity::StatementByStatement));
        let endpoint = self.endpoint.clone();
        let work_ledger = ledger.clone();
        let outcome = self
            .calls
            .run_write(
                options,
                HttpCall::new(),
                http_stop(),
                ledger,
                move |call, request| async move {
                    let result = write::run(endpoint.http(), &steps, &work_ledger, &request).await;
                    (call, result)
                },
            )
            .await;
        self.settle(outcome).await
    }

    /// Qdrant has no transaction, so a commit is never left in doubt.
    async fn resolve_commit(
        &self,
        _token: &CommitToken,
        _options: CallOptions,
    ) -> Result<CommitResolution, DriverError> {
        Ok(CommitResolution::Unresolvable)
    }

    async fn open_editor_session(
        &self,
        options: EditorSessionOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn EditorSession>, DriverError> {
        self.ensure_open()?;
        let session =
            QdrantEditorSession::open(self.endpoint.clone(), self.settings.read_only, options, cancel).await?;
        Ok(session)
    }

    async fn close(&self) -> Result<(), DriverError> {
        self.closed.store(true, Ordering::SeqCst);
        self.link.mark_lost();
        self.calls.shutdown().await;
        Ok(())
    }
}
