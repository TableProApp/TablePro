use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use deadpool::managed::{PoolError, TimeoutType};
use sqlx::Executor as _;
use tablepro_core::column::ColumnInfo;
use tablepro_core::ddl::{CharacterSet, DatabaseChoices, InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::dump::{DumpCatalog, DumpScope};
use tablepro_core::meta::{
    IndexInfo, ObjectDefinition, ObjectInfo, ObjectScope, RowIdentity, SchemaInfo, TableEstimate, TableInfo, TableRef,
};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, CommitResolution, CommitToken, Connection, DriverError, EditorSession, EditorSessionOptions,
    ErrorCategory, ForeignKeyInfo, LinkState, LinkWatch, LivenessPolicy, LoginTimeout, LossPhase, OwnedCalls,
    ReadStatement, ResultSink, RowLimit, ServerInfo, SessionFate, StreamSummary, TimeoutPhase, WorkspaceSettings,
    WriteAtomicity, WriteBatch, WriteKind, WriteLedger, WriteReport,
};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::cancel::{ControlLink, MySqlStop, StopProgress};
use crate::dialect::MySqlDialect;
use crate::dump;
use crate::editor_session::MysqlEditorSession;
use crate::errors::{map_error, map_pool_error};
use crate::flavour::MySqlFlavour;
use crate::metadata;
use crate::mysql_call::MysqlCall;
use crate::mysql_manager::{MysqlPool, probe_timeouts, workspace_timeouts};
use crate::physical::MysqlEndpoint;
use crate::session_statements::SessionLimits;
use crate::standalone::Standalone;
use crate::stream_read::stream;
use crate::table_engine;
use crate::workspace_call::{ReadOp, count_op, read_op, stream_bound_op};
use crate::write_batch::{WriteContext, WritePlan, perform, precheck};
use tablepro_core::bridged_sink;

/// A workspace's link to one MySQL or MariaDB server: a pool of four
/// connections behind the sidebar, the grid and every save.
pub(crate) struct MysqlConnection {
    endpoint: Arc<MysqlEndpoint>,
    pool: MysqlPool,
    control: Arc<ControlLink>,
    calls: OwnedCalls,
    settings: WorkspaceSettings,
    server: ServerInfo,
    dialect: Arc<MySqlDialect>,
    link: LinkWatch,
    closed: AtomicBool,
}

impl MysqlConnection {
    pub(crate) fn new(
        endpoint: Arc<MysqlEndpoint>,
        pool: MysqlPool,
        settings: WorkspaceSettings,
        flavour: MySqlFlavour,
        server: ServerInfo,
    ) -> Self {
        let grace = endpoint.liveness().cancel_grace;
        let dialect = Arc::new(MySqlDialect::new(flavour, &server));
        Self {
            control: Arc::new(ControlLink::new(endpoint.clone())),
            endpoint,
            pool,
            calls: OwnedCalls::new(grace),
            settings,
            server,
            dialect,
            link: LinkWatch::new(),
            closed: AtomicBool::new(false),
        }
    }

    fn liveness(&self) -> &LivenessPolicy {
        self.endpoint.liveness()
    }

    fn flavour(&self) -> MySqlFlavour {
        self.dialect.flavour()
    }

    fn ensure_open(&self) -> Result<(), DriverError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            });
        }
        Ok(())
    }

    /// Run one read on a pooled connection, owned by a task that outlives
    /// the caller.
    async fn read<T: Send + 'static>(&self, options: CallOptions, op: ReadOp<T>) -> Result<T, DriverError> {
        self.ensure_open()?;
        let stop = Arc::new(MySqlStop::new(self.control.clone()));
        let pool = self.pool.clone();
        let timeouts = workspace_timeouts(self.liveness());
        let work_stop = stop.clone();
        let outcome = self
            .calls
            .run_read(
                options,
                MysqlCall::new(),
                stop.clone(),
                move |mut call, request| async move {
                    if let Err(error) = call.acquire(&pool, &timeouts, &request, &work_stop).await {
                        return (call, Err(error));
                    }
                    let result = match call.connection() {
                        Ok((connection, flavour)) => op(connection, flavour).await,
                        Err(error) => Err(error),
                    };
                    (call, result)
                },
            )
            .await;
        self.settle(outcome, &stop).await
    }

    /// Run one read on a login of its own, closed after it, so it never
    /// holds a pool slot.
    async fn read_alone<T: Send + 'static>(
        &self,
        options: CallOptions,
        limits: SessionLimits,
        op: ReadOp<T>,
    ) -> Result<T, DriverError> {
        self.ensure_open()?;
        let stop = Arc::new(MySqlStop::new(self.control.clone()));
        let endpoint = self.endpoint.clone();
        let work_stop = stop.clone();
        let outcome = self
            .calls
            .run_read(
                options,
                Standalone::new(),
                stop.clone(),
                move |mut link, request| async move {
                    if let Err(error) = link.open(&endpoint, &limits, &request, &work_stop).await {
                        return (link, Err(error));
                    }
                    let result = match link.connection() {
                        Ok((connection, flavour)) => op(connection, flavour).await,
                        Err(error) => Err(error),
                    };
                    (link, result)
                },
            )
            .await;
        self.settle(outcome, &stop).await
    }

    /// Decide whether a failed call means the link itself is gone.
    ///
    /// sqlx has no keepalive on a direct route, so a dead peer shows up
    /// only as a call that times out or loses its connection. A KILL
    /// that never got through already says the route is gone; otherwise
    /// a login of its own answers the question within the cancel grace.
    async fn settle<T>(&self, outcome: Result<T, DriverError>, stop: &MySqlStop) -> Result<T, DriverError> {
        let error = match outcome {
            Ok(value) => return Ok(value),
            Err(error) => self.endpoint.explain(error).await,
        };
        if !suspects_link(&error) {
            return Err(error);
        }
        let lost = match stop.progress() {
            StopProgress::InFlight | StopProgress::Failed => true,
            StopProgress::Delivered => false,
            StopProgress::NotSent | StopProgress::NothingToStop => self
                .endpoint
                .check(self.liveness().cancel_grace)
                .await
                .is_err_and(|failure| failure.means_link_lost()),
        };
        if !lost {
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

    /// Whether the table's engine can roll back, read before the write
    /// so the ledger knows what an interruption leaves behind. DDL
    /// commits each statement whatever the engine, and a database batch
    /// names no table to look up.
    async fn atomicity(&self, batch: &WriteBatch, options: &CallOptions) -> Result<WriteAtomicity, DriverError> {
        match batch.kind {
            WriteKind::SchemaChanges | WriteKind::DatabaseChanges => return Ok(WriteAtomicity::StatementByStatement),
            WriteKind::RowChanges => {}
        }
        let table = batch.table.clone();
        // A call cancels its token when it returns, so the lookup gets a
        // child: the write that follows still answers to the caller.
        let lookup = CallOptions::new(options.deadline(), options.cancel().child_token());
        let engine = self
            .read(
                lookup,
                read_op(move |connection, flavour| {
                    Box::pin(async move { table_engine::lookup(connection, flavour, &table).await })
                }),
            )
            .await?;
        Ok(engine.atomicity())
    }

    // The server ends a read-only transaction before DDL and its other
    // implicit commits, so the session is held read-only as well.
    fn stream_limits(&self) -> SessionLimits {
        SessionLimits {
            read_only: true,
            statement_timeout: None,
            ..SessionLimits::workspace(&self.settings)
        }
    }
}

/// A call may log in for its pool, so a login nobody answered is the
/// route's silence too. A save reports its outcome around what stopped it.
fn suspects_link(error: &DriverError) -> bool {
    error.cause().suspects_link(LoginTimeout::SuspectsLink)
}

#[async_trait]
impl Connection for MysqlConnection {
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
            .unwrap_or_else(|| Instant::now() + self.liveness().probe_timeout);
        let flavour = self.flavour();
        let probing = async {
            match self.pool.timeout_get(&probe_timeouts(self.liveness())).await {
                Ok(mut object) => object
                    .connection
                    .execute("SELECT 1")
                    .await
                    .map(|_| ())
                    .map_err(|error| map_error(&error, flavour)),
                // Every slot is busy, which is not the server being gone.
                Err(PoolError::Timeout(TimeoutType::Wait)) => {
                    let bound = deadline.saturating_duration_since(Instant::now());
                    self.endpoint.check(bound).await
                }
                Err(error) => Err(map_pool_error(&error)),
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
        self.read(
            options,
            read_op(|connection, flavour| Box::pin(metadata::list_schemas(connection, flavour))),
        )
        .await
    }

    /// The schemas this engine lists are the server's databases, which a
    /// query tab can move between.
    async fn list_databases(&self, options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.list_schemas(options).await
    }

    async fn list_objects(&self, scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        let scope = scope.clone();
        self.read(
            options,
            read_op(move |connection, flavour| {
                Box::pin(async move { metadata::list_objects(connection, flavour, &scope).await })
            }),
        )
        .await
    }

    async fn lists_every_table(&self, scope: &ObjectScope, options: CallOptions) -> Result<bool, DriverError> {
        let scope = scope.clone();
        self.read(
            options,
            read_op(move |connection, flavour| {
                Box::pin(async move { metadata::lists_every_table(connection, flavour, &scope).await })
            }),
        )
        .await
    }

    async fn hides_parts_of(&self, table: &TableRef, options: CallOptions) -> Result<bool, DriverError> {
        let table = table.clone();
        let dialect = *self.dialect;
        self.read(
            options,
            read_op(move |connection, _| {
                Box::pin(async move { metadata::hides_parts_of(connection, &dialect, &table).await })
            }),
        )
        .await
    }

    async fn fetch_object_definition(
        &self,
        object: &ObjectInfo,
        options: CallOptions,
    ) -> Result<Option<ObjectDefinition>, DriverError> {
        let object = object.clone();
        let dialect = *self.dialect;
        self.read(
            options,
            read_op(move |connection, _| {
                Box::pin(async move { metadata::fetch_object_definition(connection, &dialect, &object).await })
            }),
        )
        .await
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let table = table.clone();
        self.read(
            options,
            read_op(move |connection, flavour| {
                Box::pin(async move { metadata::fetch_columns(connection, flavour, &table).await })
            }),
        )
        .await
    }

    async fn fetch_indexes(&self, table: &TableRef, options: CallOptions) -> Result<Vec<IndexInfo>, DriverError> {
        let table = table.clone();
        let dialect = *self.dialect;
        self.read(
            options,
            read_op(move |connection, _| {
                Box::pin(async move { metadata::fetch_indexes(connection, &dialect, &table).await })
            }),
        )
        .await
    }

    async fn fetch_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<ForeignKeyInfo>, DriverError> {
        let table = table.clone();
        let dialect = *self.dialect;
        self.read(
            options,
            read_op(move |connection, _| {
                Box::pin(async move { metadata::fetch_foreign_keys(connection, &dialect, &table).await })
            }),
        )
        .await
    }

    async fn fetch_outbound_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<OutboundForeignKey>, DriverError> {
        let table = table.clone();
        self.read(
            options,
            read_op(move |connection, flavour| {
                Box::pin(async move { metadata::fetch_outbound_foreign_keys(connection, flavour, &table).await })
            }),
        )
        .await
    }

    async fn fetch_inbound_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<InboundForeignKey>, DriverError> {
        let table = table.clone();
        self.read(
            options,
            read_op(move |connection, flavour| {
                Box::pin(async move { metadata::fetch_inbound_foreign_keys(connection, flavour, &table).await })
            }),
        )
        .await
    }

    async fn fetch_table_definition(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<TableDefinition, DriverError> {
        let table = table.clone();
        let dialect = *self.dialect;
        self.read(
            options,
            read_op(move |connection, _| {
                Box::pin(async move { metadata::fetch_table_definition(connection, &dialect, &table).await })
            }),
        )
        .await
    }

    async fn fetch_character_sets(&self, options: CallOptions) -> Result<Vec<CharacterSet>, DriverError> {
        self.read(
            options,
            read_op(move |connection, flavour| {
                Box::pin(async move { metadata::fetch_character_sets(connection, flavour).await })
            }),
        )
        .await
    }

    async fn fetch_database_choices(&self, options: CallOptions) -> Result<DatabaseChoices, DriverError> {
        self.read(
            options,
            read_op(move |connection, flavour| {
                Box::pin(async move { metadata::fetch_database_choices(connection, flavour).await })
            }),
        )
        .await
    }

    async fn row_identity(&self, table: &TableRef, options: CallOptions) -> Result<RowIdentity, DriverError> {
        let table = table.clone();
        let dialect = *self.dialect;
        self.read(
            options,
            read_op(move |connection, _| {
                Box::pin(async move { metadata::row_identity(connection, &dialect, &table).await })
            }),
        )
        .await
    }

    async fn table_estimate(&self, table: &TableRef, options: CallOptions) -> Result<TableEstimate, DriverError> {
        let table = table.clone();
        self.read(
            options,
            read_op(move |connection, flavour| {
                Box::pin(async move { metadata::table_estimate(connection, flavour, &table).await })
            }),
        )
        .await
    }

    async fn table_info(&self, table: &TableRef, options: CallOptions) -> Result<TableInfo, DriverError> {
        let table = table.clone();
        self.read(
            options,
            read_op(move |connection, flavour| {
                Box::pin(async move { metadata::table_info(connection, flavour, &table).await })
            }),
        )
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
        bridged_sink(sink, |relay| {
            self.read(options, stream_bound_op(statement, limit, relay))
        })
        .await
    }

    async fn count_rows(&self, statement: &Statement, options: CallOptions) -> Result<u64, DriverError> {
        self.read(options, count_op(statement.clone())).await
    }

    async fn stream_read(
        &self,
        read: &ReadStatement,
        mut sink: Box<dyn ResultSink>,
        options: CallOptions,
    ) -> Result<StreamSummary, DriverError> {
        let read = read.clone();
        self.read_alone(
            options,
            self.stream_limits(),
            read_op(move |connection, flavour| {
                Box::pin(async move { stream(connection, flavour, &read, sink.as_mut()).await })
            }),
        )
        .await
    }

    async fn read_dump_catalog(&self, scope: &DumpScope, options: CallOptions) -> Result<DumpCatalog, DriverError> {
        let scope = scope.clone();
        let dialect = *self.dialect;
        // The read sets the mode SHOW CREATE prints under, which no pooled session may keep.
        let limits = SessionLimits {
            read_only: true,
            ..SessionLimits::workspace(&self.settings)
        };
        self.read_alone(
            options,
            limits,
            read_op(move |connection, _| {
                Box::pin(async move { dump::read_catalog(connection, &dialect, &scope).await })
            }),
        )
        .await
    }

    async fn write_batch(&self, batch: &WriteBatch, options: CallOptions) -> Result<WriteReport, DriverError> {
        self.ensure_open()?;
        precheck(batch, self.settings.read_only)?;
        if batch.is_empty() {
            return Ok(WriteReport::default());
        }
        let atomicity = self.atomicity(batch, &options).await?;
        let stop = Arc::new(MySqlStop::new(self.control.clone()));
        let ledger = Arc::new(WriteLedger::new(atomicity));
        let pool = self.pool.clone();
        let timeouts = workspace_timeouts(self.liveness());
        let plan = WritePlan {
            batch: batch.clone(),
            atomicity,
            ledger: ledger.clone(),
            settings: self.settings,
        };
        let work_stop = stop.clone();
        let outcome = self
            .calls
            .run_write(
                options,
                MysqlCall::new(),
                stop.clone(),
                ledger,
                move |mut call, request| async move {
                    if let Err(error) = call.acquire(&pool, &timeouts, &request, &work_stop).await {
                        let error = match request.is_requested() {
                            true => plan.ledger.interrupted(error, SessionFate::RolledBack),
                            false => error,
                        };
                        return (call, Err(error));
                    }
                    let tainter = call.tainter();
                    let result = match call.connection() {
                        Ok((connection, flavour)) => {
                            let mut context = WriteContext {
                                connection,
                                flavour,
                                tainter,
                                request: &request,
                                stop: &work_stop,
                            };
                            perform(&mut context, &plan).await
                        }
                        Err(error) => Err(error),
                    };
                    (call, result)
                },
            )
            .await;
        self.settle(outcome, &stop).await
    }

    /// MySQL keeps no record of a transaction once its session is gone,
    /// so a lost COMMIT has no answer.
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
        let limits = SessionLimits::workspace(&self.settings);
        let session = MysqlEditorSession::open(self.endpoint.clone(), limits, options, cancel).await?;
        Ok(session)
    }

    async fn close(&self) -> Result<(), DriverError> {
        if self.closed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        self.calls.shutdown().await;
        self.pool.close();
        self.control.close().await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_route_failures_are_suspected() {
        assert!(suspects_link(&DriverError::ConnectionLost {
            during: LossPhase::Statement
        }));
        assert!(suspects_link(&DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: false
        }));
        assert!(!suspects_link(&DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: true
        }));
        assert!(!suspects_link(&DriverError::Cancelled));
        assert!(!suspects_link(&DriverError::server("syntax error")));
    }

    #[test]
    fn a_login_timeout_suspects_the_link() {
        assert!(suspects_link(&DriverError::Timeout {
            phase: TimeoutPhase::Login,
            server_cancelled: false
        }));
    }

    #[test]
    fn a_save_the_link_cut_short_suspects_it() {
        assert!(suspects_link(&DriverError::RolledBack {
            statement_index: 0,
            source: Box::new(DriverError::ConnectionLost {
                during: LossPhase::Statement
            }),
        }));
    }
}
