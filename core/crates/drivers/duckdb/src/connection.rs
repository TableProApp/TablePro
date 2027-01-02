use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use tablepro_core::ddl::{InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::dump::{DumpCatalog, DumpScope};
use tablepro_core::meta::{
    IndexInfo, ObjectInfo, ObjectScope, RowIdentity, SchemaInfo, TableEstimate, TableInfo, TableRef,
};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, CatalogBudget, ColumnInfo, CommitResolution, CommitToken, Connection, DriverError, EditorSession,
    EditorSessionOptions, FileEndpoint, ForeignKeyInfo, LinkState, LinkWatch, LivenessPolicy, LossPhase, OwnedCalls,
    QueryResult, ReadOnlyRefusal, ReadStatement, ResultSink, RowLimit, ServerInfo, SinkFlow, StopRequest,
    StreamSummary, TimeoutPhase, TransactionState, WorkspaceSettings, WriteAtomicity, WriteBatch, WriteKind,
    WriteLedger, WriteReport, bridged_sink,
};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::catalog;
use crate::dialect::DuckDbDialect;
use crate::editor_session::DuckDbEditorSession;
use crate::errors::is_interrupt;
use crate::instance::{Instance, Link};
use crate::pool::{DuckCall, LinkPool, build_pool, probe_timeouts};
use crate::result_stream::{
    Events, StreamOutcome, batch, collect, controls_transaction, count, run_bound, run_script,
    stream_bound as stream_bound_rows,
};
use crate::stop::{DuckStop, interrupt_until_settled};
use crate::write_batch;

/// The workspace's link to one database file: a pool of connections to
/// the one database instance this process keeps for the file.
pub(crate) struct DuckDbConnection {
    /// Let go at close, so the file closes once no editor tab holds it.
    instance: Mutex<Option<Arc<Instance>>>,
    catalog: String,
    pool: LinkPool,
    settings: WorkspaceSettings,
    liveness: LivenessPolicy,
    server_info: ServerInfo,
    dialect: Arc<DuckDbDialect>,
    calls: OwnedCalls,
    link: LinkWatch,
    closed: AtomicBool,
}

impl DuckDbConnection {
    /// Open the file the endpoint names, creating it first when the user
    /// asked for a new database.
    pub(crate) async fn open(
        endpoint: &FileEndpoint,
        settings: WorkspaceSettings,
        liveness: LivenessPolicy,
        given_up: CancellationToken,
    ) -> Result<Self, DriverError> {
        let opening = endpoint.clone();
        let read_only = settings.read_only;
        let (instance, version) = blocking(move || {
            let instance = Instance::open(&opening, read_only, &given_up)?;
            let version = instance
                .link()?
                .connection
                .query_row("SELECT system.main.version()", [], |row| row.get::<_, String>(0))
                .map_err(crate::errors::map_error)?;
            Ok((instance, version))
        })
        .await?;
        let pool = build_pool(&instance, &liveness)?;
        let catalog = instance.catalog().to_owned();
        Ok(Self {
            dialect: Arc::new(DuckDbDialect::for_catalog(catalog.clone())),
            catalog,
            instance: Mutex::new(Some(instance)),
            pool,
            settings,
            liveness,
            server_info: server_info(&version),
            calls: OwnedCalls::new(liveness.cancel_grace),
            link: LinkWatch::new(),
            closed: AtomicBool::new(false),
        })
    }

    fn ensure_open(&self) -> Result<(), DriverError> {
        self.instance().map(drop)
    }

    fn instance(&self) -> Result<Arc<Instance>, DriverError> {
        let held = self.instance.lock().unwrap_or_else(PoisonError::into_inner).clone();
        match (held, self.closed.load(Ordering::SeqCst)) {
            (Some(instance), false) => Ok(instance),
            _ => Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            }),
        }
    }

    /// DuckDB has no statement timeout of its own, so the workspace's
    /// is a deadline its interrupt enforces.
    fn statement_bounded(&self, options: CallOptions) -> CallOptions {
        let bound = Instant::now() + self.settings.statement_timeout;
        let deadline = match options.deadline() {
            Some(deadline) => deadline.min(bound),
            None => bound,
        };
        CallOptions::new(Some(deadline), options.cancel().clone())
    }

    /// Run one workspace read on a pool slot, under the call's own stop.
    async fn read<T, W>(&self, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(&Link, &str) -> Result<T, DriverError> + Send + 'static,
    {
        self.ensure_open()?;
        let options = self.statement_bounded(options);
        let stop = Arc::new(DuckStop::new());
        let armed = stop.clone();
        let pool = self.pool.clone();
        let timeouts = pool.timeouts();
        let catalog = self.catalog.clone();
        let read = self
            .calls
            .run_read(options, DuckCall::new(), stop, move |mut call, request| async move {
                if let Err(error) = call.acquire(&pool, &timeouts, &request).await {
                    return (call, Err(error));
                }
                armed.arm(call.stop_handle());
                let result = call.run(Some(&request), move |link| work(link, &catalog)).await;
                (call, result)
            })
            .await;
        self.watch(read).await
    }

    /// A database that hit a fatal error refuses everything after it, so
    /// the link is gone for good. A call that lost its connection says so
    /// only when a connection of its own confirms it: one given up after a
    /// stop that did not settle leaves the database as it was.
    async fn watch<T>(&self, result: Result<T, DriverError>) -> Result<T, DriverError> {
        if matches!(result, Err(DriverError::ConnectionLost { .. }))
            && !self.closed.load(Ordering::SeqCst)
            && self.database_failed().await
        {
            self.link.mark_lost();
        }
        result
    }

    /// Whether the database refuses a new connection's `SELECT 1`, as it
    /// does after a fatal error. A check that gets no answer within the
    /// probe timeout proves nothing, and the caller is not held past it.
    async fn database_failed(&self) -> bool {
        let Ok(instance) = self.instance() else {
            return false;
        };
        let checking = blocking(move || batch(&instance.link()?, "SELECT 1"));
        matches!(
            tokio::time::timeout(self.liveness.probe_timeout, checking).await,
            Ok(Err(DriverError::ConnectionLost { .. }))
        )
    }

    /// A connection of the call's own, for a probe that found every slot
    /// busy and for a streamed read.
    async fn own_call(&self) -> Result<DuckCall, DriverError> {
        let instance = self.instance()?;
        blocking(move || instance.workspace_link()).await.map(DuckCall::own)
    }
}

// `version()` reads `v1.5.6`; the release is named without the `v`.
fn server_info(version: &str) -> ServerInfo {
    let release = version.strip_prefix('v').unwrap_or(version);
    let numbers: Vec<u32> = release
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|part| part.parse().ok())
        .collect();
    let part = |index: usize| numbers.get(index).copied().unwrap_or(0);
    ServerInfo::library("DuckDB", version, part(0), part(1), part(2)).with_release(release)
}

// DuckDB reads, prints and saves the file's expressions one call per level with no limit of its own; 8 MiB is the
// stack its CLI runs on, where a runtime's blocking thread has 2 (ADR 0030).
const DUCKDB_STACK_BYTES: usize = 8 << 20;

pub(crate) fn on_duckdb_stack<T, W>(work: W) -> Result<T, DriverError>
where
    T: Send,
    W: FnOnce() -> T + Send,
{
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("duckdb".to_owned())
            .stack_size(DUCKDB_STACK_BYTES)
            .spawn_scoped(scope, work)
            .map_err(|error| DriverError::Protocol(format!("could not start a thread for DuckDB: {error}")))?
            .join()
            .map_err(|_| DriverError::Protocol("DuckDB failed inside a call".to_owned()))
    })
}

/// Run DuckDB work that blocks, off the async threads.
pub(crate) async fn blocking<T, W>(work: W) -> Result<T, DriverError>
where
    T: Send + 'static,
    W: FnOnce() -> Result<T, DriverError> + Send + 'static,
{
    tokio::task::spawn_blocking(move || on_duckdb_stack(work))
        .await
        .map_err(|error| DriverError::Protocol(format!("DuckDB work stopped: {error}")))?
        .and_then(|result| result)
}

/// Hand a run's events to `sink` while `produce` makes them on the
/// connection the call holds. A sink that goes stops the run.
pub(crate) async fn stream_into<P>(
    call: &mut DuckCall,
    request: Option<&StopRequest>,
    sink: &mut dyn ResultSink,
    produce: P,
) -> Result<StreamOutcome, DriverError>
where
    P: FnOnce(&Link, &mut Events) -> Result<StreamOutcome, DriverError> + Send + 'static,
{
    let handle = call.stop_handle();
    let (sender, mut receiver) = tokio::sync::mpsc::channel(2);
    let running = call.run(request, move |link| produce(link, &mut Events::new(sender)));
    let forwarding = async move {
        let mut gone = false;
        while let Some(event) = receiver.recv().await {
            if sink.accept(event).await == SinkFlow::ConsumerGone {
                gone = true;
                break;
            }
        }
        if gone {
            // Stop reading and interrupt the chunk the worker is on, so it gives way at once
            // instead of finishing an expensive chunk no one will read and holding the connection
            // until the deadline. Dropping the receiver first makes the worker's next send fail fast.
            drop(receiver);
            if let Some(handle) = &handle {
                interrupt_until_settled(handle).await;
            }
        }
        gone
    };
    let (outcome, gone) = tokio::join!(running, forwarding);
    match outcome {
        Ok(mut outcome) => {
            outcome.consumer_gone |= gone;
            Ok(outcome)
        }
        // The interrupt above stopped the worker's chunk; that is the gone sink, not a failure.
        Err(error) if gone && is_interrupt(&error) => Ok(StreamOutcome {
            consumer_gone: true,
            ..StreamOutcome::default()
        }),
        Err(error) => Err(error),
    }
}

#[async_trait]
impl Connection for DuckDbConnection {
    fn server_info(&self) -> &ServerInfo {
        &self.server_info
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

    /// With every slot busy, the probe asks on a connection of its own.
    async fn probe(&self, options: CallOptions) -> Result<(), DriverError> {
        self.ensure_open()?;
        let call = match self.pool.timeout_get(&probe_timeouts(&self.liveness)).await {
            Ok(object) => DuckCall::pooled(object),
            Err(_) => self.own_call().await?,
        };
        let stop = Arc::new(DuckStop::new());
        stop.arm(call.stop_handle());
        let probed = self
            .calls
            .run_read(options, call, stop, |mut call, request| async move {
                let result = call.run(Some(&request), |link| batch(link, "SELECT 1")).await;
                (call, result)
            })
            .await;
        let probed = match probed {
            Err(DriverError::Timeout { .. }) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            }),
            other => other,
        };
        self.watch(probed).await
    }

    async fn list_schemas(&self, options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.read(options, catalog::list_schemas).await
    }

    async fn list_objects(&self, scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        let scope = scope.clone();
        self.read(options, move |link, catalog| {
            catalog::list_objects(link, catalog, &scope, &mut CatalogBudget::default())
        })
        .await
    }

    async fn lists_every_table(&self, _scope: &ObjectScope, _options: CallOptions) -> Result<bool, DriverError> {
        Ok(true)
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let table = table.clone();
        self.read(options, move |link, catalog| {
            catalog::fetch_columns(link, catalog, &table, &mut CatalogBudget::default())
        })
        .await
    }

    async fn fetch_indexes(&self, table: &TableRef, options: CallOptions) -> Result<Vec<IndexInfo>, DriverError> {
        let table = table.clone();
        self.read(options, move |link, catalog| {
            catalog::fetch_indexes(link, catalog, &table, &mut CatalogBudget::default())
        })
        .await
    }

    async fn fetch_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<ForeignKeyInfo>, DriverError> {
        let table = table.clone();
        self.read(options, move |link, catalog| {
            catalog::fetch_foreign_keys(link, catalog, &table, &mut CatalogBudget::default())
        })
        .await
    }

    async fn fetch_outbound_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<OutboundForeignKey>, DriverError> {
        let table = table.clone();
        self.read(options, move |link, catalog| {
            catalog::outbound_foreign_keys(link, catalog, &table, &mut CatalogBudget::default())
        })
        .await
    }

    async fn fetch_inbound_foreign_keys(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<Vec<InboundForeignKey>, DriverError> {
        let table = table.clone();
        self.read(options, move |link, catalog| {
            catalog::inbound_foreign_keys(link, catalog, &table, &mut CatalogBudget::default())
        })
        .await
    }

    async fn fetch_table_definition(
        &self,
        table: &TableRef,
        options: CallOptions,
    ) -> Result<TableDefinition, DriverError> {
        let table = table.clone();
        // One transaction, so the parts come from the same moment.
        self.read(options, move |link, catalog| {
            batch(link, "BEGIN TRANSACTION READ ONLY")?;
            let definition = catalog::fetch_table_definition(link, catalog, &table, &mut CatalogBudget::default());
            link.hold_stops();
            batch(link, "ROLLBACK")?;
            definition
        })
        .await
    }

    async fn read_dump_catalog(&self, scope: &DumpScope, options: CallOptions) -> Result<DumpCatalog, DriverError> {
        let scope = scope.clone();
        // One transaction, so the parts come from the same moment.
        self.read(options, move |link, catalog| {
            batch(link, "BEGIN TRANSACTION READ ONLY")?;
            let read = crate::dump::read_dump_catalog(link, catalog, &scope);
            link.hold_stops();
            batch(link, "ROLLBACK")?;
            read
        })
        .await
    }

    async fn row_identity(&self, table: &TableRef, options: CallOptions) -> Result<RowIdentity, DriverError> {
        let table = table.clone();
        self.read(options, move |link, catalog| {
            catalog::row_identity(link, catalog, &table, &mut CatalogBudget::default())
        })
        .await
    }

    async fn table_estimate(&self, table: &TableRef, options: CallOptions) -> Result<TableEstimate, DriverError> {
        let table = table.clone();
        self.read(options, move |link, catalog| {
            catalog::table_estimate(link, catalog, &table)
        })
        .await
    }

    async fn table_info(&self, table: &TableRef, options: CallOptions) -> Result<TableInfo, DriverError> {
        let table = table.clone();
        self.read(options, move |link, catalog| catalog::table_info(link, catalog, &table))
            .await
    }

    async fn query_bound(
        &self,
        statement: &Statement,
        limit: RowLimit,
        options: CallOptions,
    ) -> Result<QueryResult, DriverError> {
        let statement = statement.clone();
        self.read(options, move |link, _| collect(link, &statement, Some(limit)))
            .await
    }

    // Inside a read-only transaction, the Arrow chunks stream into the sink as the driver reads them
    // off DuckDB's streaming result, so the rows are not gathered whole first. The sink bounds what one
    // chunk of large values keeps, and a gone sink ends the read.
    async fn stream_bound(
        &self,
        statement: &Statement,
        limit: RowLimit,
        sink: &mut dyn ResultSink,
        options: CallOptions,
    ) -> Result<(), DriverError> {
        self.ensure_open()?;
        let statement = statement.clone();
        let options = self.statement_bounded(options);
        let pool = self.pool.clone();
        let timeouts = pool.timeouts();
        bridged_sink(sink, move |relay| {
            let stop = Arc::new(DuckStop::new());
            let armed = stop.clone();
            async move {
                let mut relay = relay;
                let streamed = self
                    .calls
                    .run_read(options, DuckCall::new(), stop, move |mut call, request| async move {
                        if let Err(error) = call.acquire(&pool, &timeouts, &request).await {
                            return (call, Err(error));
                        }
                        armed.arm(call.stop_handle());
                        let outcome = stream_into(&mut call, Some(&request), relay.as_mut(), move |link, events| {
                            batch(link, "BEGIN TRANSACTION READ ONLY")?;
                            let streamed = stream_bound_rows(link, &statement, limit, events);
                            link.hold_stops();
                            let _ = batch(link, "ROLLBACK");
                            streamed
                        })
                        .await;
                        (call, outcome)
                    })
                    .await;
                let streamed = self.watch(streamed).await?;
                // The sink stopped reading, so the read did not run to its end.
                if streamed.consumer_gone {
                    return Err(DriverError::Cancelled);
                }
                Ok(())
            }
        })
        .await
    }

    async fn count_rows(&self, statement: &Statement, options: CallOptions) -> Result<u64, DriverError> {
        let statement = statement.clone();
        self.read(options, move |link, _| count(link, &statement)).await
    }

    // Inside a read-only transaction, so user SQL that writes is refused by DuckDB itself.
    async fn stream_read(
        &self,
        read: &ReadStatement,
        sink: Box<dyn ResultSink>,
        options: CallOptions,
    ) -> Result<StreamSummary, DriverError> {
        self.ensure_open()?;
        if let ReadStatement::User(sql) = read
            && controls_transaction(sql.as_str())
        {
            return Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard));
        }
        let call = self.own_call().await?;
        let stop = Arc::new(DuckStop::new());
        stop.arm(call.stop_handle());
        let read = read.clone();
        let streamed = self
            .calls
            .run_read(options, call, stop, move |mut call, request| async move {
                let mut sink = sink;
                let result = stream_into(&mut call, Some(&request), sink.as_mut(), move |link, events| {
                    batch(link, "BEGIN TRANSACTION READ ONLY")?;
                    let streamed = match &read {
                        ReadStatement::Generated(statement) => run_bound(link, statement, events),
                        ReadStatement::User(sql) => run_script(
                            link,
                            sql.as_str(),
                            None,
                            events,
                            &|| false,
                            None,
                            TransactionState::InTransaction,
                        ),
                    };
                    link.hold_stops();
                    let _ = batch(link, "ROLLBACK");
                    streamed
                })
                .await;
                (call, result)
            })
            .await;
        let streamed = self.watch(streamed).await?;
        // The sink stopped reading, so the read did not run to its end.
        if streamed.consumer_gone {
            return Err(DriverError::Cancelled);
        }
        Ok(StreamSummary::new(streamed.rows))
    }

    async fn write_batch(&self, batch: &WriteBatch, options: CallOptions) -> Result<WriteReport, DriverError> {
        if self.settings.read_only {
            return Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard));
        }
        if batch.is_empty() {
            return Ok(WriteReport::default());
        }
        batch.foreign_keys.require_enforced()?;
        self.ensure_open()?;
        // A schema change runs as long as it takes: one stopped halfway
        // by the statement timeout would only roll back.
        let options = match batch.kind {
            WriteKind::RowChanges => self.statement_bounded(options),
            WriteKind::SchemaChanges | WriteKind::DatabaseChanges => options,
        };
        let ledger = Arc::new(WriteLedger::new(WriteAtomicity::Transactional));
        let recorded = ledger.clone();
        let stop = Arc::new(DuckStop::new());
        let armed = stop.clone();
        let pool = self.pool.clone();
        let timeouts = pool.timeouts();
        let batch = batch.clone();
        let written = self
            .calls
            .run_write(
                options,
                DuckCall::new(),
                stop,
                ledger,
                move |mut call, request| async move {
                    if let Err(error) = call.acquire(&pool, &timeouts, &request).await {
                        return (call, Err(error));
                    }
                    armed.arm(call.stop_handle());
                    let stopping = request.clone();
                    let outcome = call
                        .run(Some(&request), move |link| {
                            Ok(write_batch::run(link, &batch, &recorded, &stopping))
                        })
                        .await;
                    let result = match outcome {
                        Ok((result, reusable)) => {
                            if !reusable {
                                call.taint();
                            }
                            result
                        }
                        Err(error) => Err(error),
                    };
                    (call, result)
                },
            )
            .await;
        self.watch(written).await
    }

    /// DuckDB commits on the local file, so a COMMIT never goes out over
    /// a link that can fail, and there is no token to ask about.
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
        let session = DuckDbEditorSession::open(self.instance()?, options, &self.liveness, cancel).await?;
        Ok(Arc::new(session))
    }

    async fn close(&self) -> Result<(), DriverError> {
        self.closed.store(true, Ordering::SeqCst);
        self.calls.shutdown().await;
        self.pool.close();
        let instance = self.instance.lock().unwrap_or_else(PoisonError::into_inner).take();
        // DuckDB closes the file as the last connection to it goes, which
        // checkpoints it: not on an async thread.
        if let Some(instance) = instance {
            let _ = blocking(move || {
                drop(instance);
                Ok(())
            })
            .await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call given up after a stop that did not settle synthesizes a
    /// lost connection, which leaves a healthy database's link live.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_lost_call_on_a_healthy_database_keeps_the_link() {
        let directory = tempfile::tempdir().unwrap();
        let endpoint = FileEndpoint::create_new(directory.path().join("live.duckdb")).unwrap();
        let liveness = tablepro_test_support::conformance::test_liveness();
        let connection = DuckDbConnection::open(
            &endpoint,
            WorkspaceSettings::workspace(false),
            liveness,
            CancellationToken::new(),
        )
        .await
        .unwrap();

        let lost: Result<(), DriverError> = Err(DriverError::ConnectionLost {
            during: LossPhase::Statement,
        });
        let _ = connection.watch(lost).await;

        assert_eq!(connection.link_state(), LinkState::Live);
        connection.close().await.unwrap();
    }

    #[test]
    fn the_version_reads_as_its_parts() {
        let info = server_info("v1.5.6");

        assert_eq!(
            info,
            ServerInfo::library("DuckDB", "v1.5.6", 1, 5, 6).with_release("1.5.6")
        );
        assert_eq!(info.report(), None, "a leading v says nothing more");
    }
}
