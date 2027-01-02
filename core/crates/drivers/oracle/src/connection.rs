use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use deadpool::managed::{Object, PoolError, TimeoutType};
use tablepro_core::admin::PrincipalManagement;
use tablepro_core::column::ColumnInfo;
use tablepro_core::ddl::{InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::dump::{DumpCatalog, DumpScope, TableScript};
use tablepro_core::meta::{
    IndexInfo, ObjectDefinition, ObjectInfo, ObjectScope, RowIdentity, SchemaInfo, TableEstimate, TableInfo, TableRef,
};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, CatalogDetails, CommitResolution, CommitToken, Connection, ConnectionWarning, DriverError,
    EditorSession, EditorSessionOptions, ErrorCategory, ForeignKeyInfo, LinkState, LinkWatch, LivenessPolicy,
    LoginTimeout, LossPhase, OwnedCalls, ReadStatement, ResultSink, RowLimit, ServerInfo, SessionFate, StreamSummary,
    TimeoutPhase, WorkspaceSettings, WriteBatch, WriteKind, WriteLedger, WriteReport, bridged_sink,
};
use tokio::sync::RwLock;
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::call::OracleCall;
use crate::catalog;
use crate::dialect::OracleDialect;
use crate::dump;
use crate::editor_session::OracleEditorSession;
use crate::encode::{as_binds, encode_params};
use crate::endpoint::OracleEndpoint;
use crate::errors::{has_no_room_for_a_session, map_pool_error};
use crate::pool::{OraclePool, probe_timeouts, workspace_timeouts};
use crate::read_only_guard::refuse_writes;
use crate::server::Server;
use crate::session::Session;
use crate::stop::OracleStop;
use crate::write_batch::{atomicity, perform};

pub(crate) struct OracleConnection {
    endpoint: Arc<OracleEndpoint>,
    pool: OraclePool,
    // The person's session, once it took the pool's only connection. A read holds the lock while it has one of the pool.
    sharing: Arc<RwLock<Option<Arc<OracleEditorSession>>>>,
    calls: OwnedCalls,
    settings: WorkspaceSettings,
    server: Arc<Server>,
    dialect: Arc<OracleDialect>,
    link: LinkWatch,
    warnings: Vec<ConnectionWarning>,
    closed: AtomicBool,
}

impl OracleConnection {
    pub(crate) fn new(
        endpoint: Arc<OracleEndpoint>,
        pool: OraclePool,
        settings: WorkspaceSettings,
        server: Server,
        warnings: Vec<ConnectionWarning>,
    ) -> Self {
        Self {
            warnings,
            calls: OwnedCalls::new(endpoint.liveness().cancel_grace),
            endpoint,
            pool,
            sharing: Arc::default(),
            settings,
            dialect: Arc::new(OracleDialect::of(&server)),
            server: Arc::new(server),
            link: LinkWatch::new(),
            closed: AtomicBool::new(false),
        }
    }

    pub(crate) fn server(&self) -> &Server {
        &self.server
    }

    fn liveness(&self) -> &LivenessPolicy {
        self.endpoint.liveness()
    }

    #[cfg(feature = "debugger")]
    pub(crate) fn endpoint(&self) -> &Arc<OracleEndpoint> {
        &self.endpoint
    }

    #[cfg(feature = "debugger")]
    pub(crate) fn is_read_only(&self) -> bool {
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

    // Oracle has no statement timeout of its own, so the workspace's is the call's deadline when it is nearer.
    pub(crate) async fn read<T, W>(&self, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(&Session<'_>, &Server) -> Result<T, DriverError> + Send + 'static,
    {
        self.ensure_open()?;
        let options = bounded(&options, self.settings.statement_timeout);
        let server = self.server.clone();
        let own = tokio::select! {
            biased;
            () = options.cancel().cancelled() => return Err(DriverError::Cancelled),
            own = self.sharing.clone().read_owned() => own,
        };
        if let Some(session) = own.as_ref().cloned() {
            drop(own);
            return session.read(options, move |session| work(session, &server)).await;
        }
        let stop = Arc::new(OracleStop::default());
        let (pool, timeouts) = (self.pool.clone(), workspace_timeouts(self.liveness()));
        let work_stop = stop.clone();
        let outcome = self
            .calls
            .run_read(options, OracleCall::new(), stop, move |mut call, request| async move {
                let _own = own;
                let result = match call.acquire(&pool, &timeouts, &request).await {
                    Ok(()) => {
                        call.read(&work_stop, &request, move |session| work(session, &server))
                            .await
                    }
                    Err(error) => Err(error),
                };
                (call, result)
            })
            .await;
        self.settle(outcome).await
    }

    // Waits for the reads that run now, so the connection they have is there to take.
    async fn share(
        &self,
        refused: DriverError,
        options: &EditorSessionOptions,
        cancel: &CancellationToken,
    ) -> Result<Arc<OracleEditorSession>, DriverError> {
        let sharing = cancel.run_until_cancelled(self.sharing.write()).await;
        let mut sharing = sharing.ok_or(DriverError::Cancelled)?;
        let Ok(own) = self.pool.timeout_get(&workspace_timeouts(self.liveness())).await else {
            return Err(refused);
        };
        let session = OracleEditorSession::open_on(Object::take(own), &self.endpoint, options, cancel).await?;
        *sharing = Some(session.clone());
        Ok(session)
    }

    async fn stream_into(
        &self,
        options: CallOptions,
        statement: Statement,
        limit: RowLimit,
        mut sink: Box<dyn ResultSink>,
    ) -> Result<(), DriverError> {
        self.ensure_open()?;
        let options = bounded(&options, self.settings.statement_timeout);
        let stop = Arc::new(OracleStop::default());
        let (pool, timeouts) = (self.pool.clone(), workspace_timeouts(self.liveness()));
        let work_stop = stop.clone();
        let outcome = self
            .calls
            .run_read(options, OracleCall::new(), stop, move |mut call, request| async move {
                if let Err(error) = call.acquire(&pool, &timeouts, &request).await {
                    return (call, Err(error));
                }
                let result = call
                    .stream(&work_stop, &request, sink.as_mut(), move |session, events| {
                        let params = encode_params(statement.params())?;
                        let first = limit.get().saturating_add(1);
                        let mut read = session.open_query(statement.sql(), &as_binds(&params), first)?;
                        session.stream(&mut read, Some(limit), events)
                    })
                    .await;
                (call, result)
            })
            .await;
        self.settle(outcome).await.map(drop)
    }

    // A connection of its own answers whether a failed call means the server is gone.
    async fn settle<T>(&self, outcome: Result<T, DriverError>) -> Result<T, DriverError> {
        let error = match outcome {
            Ok(value) => return Ok(value),
            Err(error) => self.endpoint.explain(error).await,
        };
        if !error.cause().suspects_link(LoginTimeout::SuspectsLink) {
            return Err(error);
        }
        let checked = self.endpoint.check(self.liveness().cancel_grace).await;
        if !checked.is_err_and(|failure| failure.means_link_lost()) {
            return Err(error);
        }
        self.link.mark_lost();
        Err(match error {
            DriverError::Timeout { .. } => DriverError::ConnectionLost {
                during: LossPhase::Statement,
            },
            other => other,
        })
    }
}

fn bounded(options: &CallOptions, limit: Duration) -> CallOptions {
    let limit = Instant::now() + limit;
    let deadline = options.deadline().map_or(limit, |deadline| deadline.min(limit));
    CallOptions::new(Some(deadline), options.cancel().clone())
}

#[async_trait]
impl Connection for OracleConnection {
    #[cfg(feature = "debugger")]
    fn routine_debugger(&self) -> Option<&dyn tablepro_core::debug::RoutineDebugger> {
        Some(self)
    }

    fn server_info(&self) -> &ServerInfo {
        &self.server.info
    }

    fn principals(&self) -> Option<&dyn PrincipalManagement> {
        Some(self)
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

    fn catalog_details(&self) -> Option<&dyn CatalogDetails> {
        Some(self)
    }

    async fn probe(&self, options: CallOptions) -> Result<(), DriverError> {
        self.ensure_open()?;
        let deadline = options
            .deadline()
            .unwrap_or_else(|| Instant::now() + self.liveness().probe_timeout);
        let probing = async {
            match self.pool.timeout_get(&probe_timeouts(self.liveness())).await {
                Ok(link) => link.ping().await,
                // Every slot is busy, which is not the server being gone.
                Err(PoolError::Timeout(TimeoutType::Wait)) => {
                    let bound = deadline.saturating_duration_since(Instant::now());
                    self.endpoint.check(bound).await
                }
                Err(error) => Err(map_pool_error(error)),
            }
        };
        let outcome = tokio::select! {
            () = options.cancel().cancelled() => Err(DriverError::Cancelled),
            outcome = tokio::time::timeout_at(deadline, probing) => outcome.unwrap_or(Err(DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            })),
        };
        if let Err(error) = &outcome
            && matches!(error.category(), ErrorCategory::Network | ErrorCategory::ConnectionLost)
        {
            self.link.mark_lost();
        }
        outcome
    }

    async fn list_schemas(&self, options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.read(options, catalog::schemas).await
    }

    async fn list_objects(&self, scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        let scope = scope.clone();
        self.read(options, move |session, server| {
            catalog::objects(session, server, &scope)
        })
        .await
    }

    async fn lists_every_table(&self, scope: &ObjectScope, options: CallOptions) -> Result<bool, DriverError> {
        let scope = scope.clone();
        self.read(options, move |session, server| {
            catalog::lists_every_table(session, server, &scope)
        })
        .await
    }

    async fn hides_parts_of(&self, table: &TableRef, options: CallOptions) -> Result<bool, DriverError> {
        let relation = self.server.relation(table);
        self.read(options, move |session, _| catalog::hides_parts_of(session, &relation))
            .await
    }

    async fn fetch_object_definition(
        &self,
        object: &ObjectInfo,
        options: CallOptions,
    ) -> Result<Option<ObjectDefinition>, DriverError> {
        let object = object.clone();
        self.read(options, move |session, server| {
            catalog::object_definition(session, server, &object)
        })
        .await
    }

    async fn read_dump_catalog(&self, scope: &DumpScope, options: CallOptions) -> Result<DumpCatalog, DriverError> {
        let scope = scope.clone();
        let dialect = *self.dialect;
        self.read(options, move |session, server| {
            dump::read_dump_catalog(session, server, &dialect, &scope)
        })
        .await
    }

    async fn fetch_table_script(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Option<TableScript>, DriverError> {
        let relation = self.server.relation(table);
        let dialect = *self.dialect;
        self.read(options, move |session, server| {
            dump::read_table_script(session, server, &dialect, relation)
        })
        .await
    }

    async fn fetch_object_script(
        &self,
        object: &ObjectInfo,
        options: CallOptions,
    ) -> Result<Option<TableScript>, DriverError> {
        let object = object.clone();
        self.read(options, move |session, server| {
            dump::read_object_script(session, server, &object)
        })
        .await
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let relation = self.server.relation(table);
        self.read(options, move |session, server| {
            catalog::columns(session, server, &relation)
        })
        .await
    }

    async fn fetch_indexes(&self, table: &TableRef, options: CallOptions) -> Result<Vec<IndexInfo>, DriverError> {
        let relation = self.server.relation(table);
        self.read(options, move |session, _| catalog::indexes(session, &relation))
            .await
    }

    async fn fetch_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<ForeignKeyInfo>, DriverError> {
        let relation = self.server.relation(table);
        self.read(options, move |session, _| catalog::foreign_keys(session, &relation))
            .await
    }

    // Oracle refuses a key between two types (ORA-02267), so both sides compare alike.
    async fn fetch_outbound_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<OutboundForeignKey>, DriverError> {
        let keys = self.fetch_foreign_keys(table, options).await?;
        Ok(keys
            .into_iter()
            .map(|key| OutboundForeignKey {
                key,
                parent_compares_alike: true,
            })
            .collect())
    }

    async fn fetch_inbound_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<InboundForeignKey>, DriverError> {
        let relation = self.server.relation(table);
        self.read(options, move |session, _| {
            catalog::inbound_foreign_keys(session, &relation)
        })
        .await
    }

    async fn fetch_table_definition(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<TableDefinition, DriverError> {
        let table = table.clone();
        self.read(options, move |session, server| {
            catalog::table_definition(session, server, &table)
        })
        .await
    }

    async fn row_identity(&self, table: &TableRef, options: CallOptions) -> Result<RowIdentity, DriverError> {
        let relation = self.server.relation(table);
        self.read(options, move |session, _| catalog::row_identity(session, &relation))
            .await
    }

    async fn table_estimate(&self, table: &TableRef, options: CallOptions) -> Result<TableEstimate, DriverError> {
        let relation = self.server.relation(table);
        self.read(options, move |session, _| catalog::table_estimate(session, &relation))
            .await
    }

    async fn table_info(&self, table: &TableRef, options: CallOptions) -> Result<TableInfo, DriverError> {
        let relation = self.server.relation(table);
        self.read(options, move |session, server| {
            catalog::table_info(session, server, &relation)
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
        bridged_sink(sink, |relay| self.stream_into(options, statement.clone(), limit, relay)).await
    }

    async fn count_rows(&self, statement: &Statement, options: CallOptions) -> Result<u64, DriverError> {
        let statement = statement.clone();
        self.read(options, move |session, _| session.count(&statement)).await
    }

    async fn stream_read(
        &self,
        read: &ReadStatement,
        mut sink: Box<dyn ResultSink>,
        options: CallOptions,
    ) -> Result<StreamSummary, DriverError> {
        self.ensure_open()?;
        if let ReadStatement::User(sql) = read {
            refuse_writes(sql.as_str())?;
        }
        let stop = Arc::new(OracleStop::default());
        let (endpoint, read, work_stop) = (self.endpoint.clone(), read.clone(), stop.clone());
        let outcome = self
            .calls
            .run_read(options, OracleCall::new(), stop, move |mut call, request| async move {
                if let Err(error) = call.open(&endpoint, &request).await {
                    return (call, Err(error));
                }
                let result = call
                    .stream(&work_stop, &request, sink.as_mut(), move |session, events| {
                        let mut open = match &read {
                            ReadStatement::Generated(statement) => {
                                let params = encode_params(statement.params())?;
                                session.open_export(statement.sql(), &as_binds(&params))?
                            }
                            ReadStatement::User(sql) => session.open_export(sql.as_str(), &[])?,
                        };
                        session.stream(&mut open, None, events)
                    })
                    .await;
                (call, result.map(StreamSummary::new))
            })
            .await;
        self.settle(outcome).await
    }

    async fn write_batch(&self, batch: &WriteBatch, options: CallOptions) -> Result<WriteReport, DriverError> {
        self.ensure_open()?;
        batch.precheck(self.settings.read_only)?;
        // A structure change may run long: the call's own deadline and cancel still bound it.
        let options = match batch.kind {
            WriteKind::RowChanges => bounded(&options, self.settings.statement_timeout),
            WriteKind::SchemaChanges | WriteKind::DatabaseChanges => options,
        };
        let stop = Arc::new(OracleStop::default());
        let ledger = Arc::new(WriteLedger::new(atomicity(batch.kind)));
        let (pool, timeouts) = (self.pool.clone(), workspace_timeouts(self.liveness()));
        let (work_stop, work_ledger, batch) = (stop.clone(), ledger.clone(), batch.clone());
        let outcome = self
            .calls
            .run_write(
                options,
                OracleCall::new(),
                stop,
                ledger,
                move |mut call, request| async move {
                    if let Err(error) = call.acquire(&pool, &timeouts, &request).await {
                        let error = match request.is_requested() {
                            true => work_ledger.interrupted(error, SessionFate::RolledBack),
                            false => error,
                        };
                        return (call, Err(error));
                    }
                    let work_request = request.clone();
                    let result = call
                        .write(&work_stop, move |session| {
                            perform(session, &batch, &work_ledger, &work_request)
                        })
                        .await;
                    (call, result)
                },
            )
            .await;
        self.settle(outcome).await
    }

    // Oracle can be asked about a transaction only with a grant few logins have.
    async fn resolve_commit(
        &self,
        _token: &CommitToken,
        _options: CallOptions,
    ) -> Result<CommitResolution, DriverError> {
        self.ensure_open()?;
        Ok(CommitResolution::Unresolvable)
    }

    fn warnings(&self) -> Vec<ConnectionWarning> {
        self.warnings.clone()
    }

    async fn open_editor_session(
        &self,
        options: EditorSessionOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn EditorSession>, DriverError> {
        self.ensure_open()?;
        match OracleEditorSession::open(&self.endpoint, &options, &cancel).await {
            Err(refused) if options.may_share_connection && has_no_room_for_a_session(&refused) => {
                Ok(self.share(refused, &options, &cancel).await?)
            }
            opened => Ok(opened?),
        }
    }

    async fn close(&self) -> Result<(), DriverError> {
        if self.closed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        self.calls.shutdown().await;
        self.pool.close();
        Ok(())
    }
}
