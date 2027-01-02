use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_core::column::{ColumnDefault, ColumnInfo, ColumnType, ResultColumn};
use tablepro_core::ddl::{ColumnAttributes, ColumnDefinition, InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{
    IndexInfo, ObjectInfo, ObjectKind, ObjectScope, RowCountEstimate, RowIdentity, SchemaInfo, TableEstimate, TableRef,
};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, CommitResolution, CommitToken, Connection, DriverError, EditorSession, EditorSessionOptions,
    EngineStop, ForeignKeyInfo, LinkState, LinkWatch, LoginTimeout, LossPhase, OwnedCalls, QueryResult, ReadEmitter,
    ReadOnlyRefusal, ReadStatement, ResultSink, RowLimit, ServerInfo, StopDelivery, StopReason, StreamSummary,
    TimeoutPhase, UnsupportedFeature, WorkspaceSettings, WriteBatch, WriteReport, bridged_sink,
};
use tablepro_net::http::HttpCall;
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::dialect::InfluxDialect;
use crate::editor_session::InfluxEditorSession;
use crate::endpoint::InfluxEndpoint;
use crate::influxql;
use crate::response::StatementResult;

/// A workspace's link to one InfluxDB server. Every call is a fresh HTTP
/// request over a pooled connection, so a slow read holds nothing else up.
pub(crate) struct InfluxConnection {
    endpoint: Arc<InfluxEndpoint>,
    calls: OwnedCalls,
    settings: WorkspaceSettings,
    server: ServerInfo,
    dialect: Arc<InfluxDialect>,
    link: LinkWatch,
    closed: AtomicBool,
}

/// Dropping the request is the stop: the server ends the query when its
/// HTTP connection closes. Nothing else goes out, so nothing arrives late.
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

impl InfluxConnection {
    pub(crate) fn new(endpoint: Arc<InfluxEndpoint>, settings: WorkspaceSettings, server: ServerInfo) -> Self {
        Self {
            calls: OwnedCalls::new(endpoint.liveness().cancel_grace),
            endpoint,
            settings,
            server,
            dialect: Arc::new(InfluxDialect),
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

    /// The protocol has no statement timeout, so the workspace's is a
    /// deadline the driver keeps.
    fn statement_bounded(&self, options: CallOptions) -> CallOptions {
        let bound = Instant::now() + self.settings.statement_timeout;
        let deadline = options.deadline().map_or(bound, |deadline| deadline.min(bound));
        CallOptions::new(Some(deadline), options.cancel().clone())
    }

    /// Run one read on a fresh HTTP request, on a task that outlives the
    /// caller. A stop drops the request, which stops the query.
    async fn read<T, W, Fut>(&self, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(Arc<InfluxEndpoint>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, DriverError>> + Send + 'static,
    {
        self.ensure_open()?;
        let endpoint = self.endpoint.clone();
        let outcome = self
            .calls
            .run_read(
                options,
                HttpCall::new(),
                Arc::new(RequestStop),
                move |call, request| async move {
                    let result = tokio::select! {
                        biased;
                        result = work(endpoint) => result,
                        () = request.requested() => Err(stop_cause(request.reason())),
                    };
                    (call, result)
                },
            )
            .await;
        self.settle(outcome).await
    }

    /// Decide whether a failed call means the link itself is gone: a
    /// request of its own answers within the cancel grace, or the route
    /// is gone.
    async fn settle<T>(&self, outcome: Result<T, DriverError>) -> Result<T, DriverError> {
        let error = match outcome {
            Ok(value) => return Ok(value),
            Err(error) => self.endpoint.explain(error).await,
        };
        if !error.suspects_link(LoginTimeout::SaysNothing) {
            return Err(error);
        }
        let checked = self.endpoint.check(self.endpoint.liveness().cancel_grace).await;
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

/// The names of a single-column `SHOW` answer, such as `SHOW DATABASES`
/// or `SHOW MEASUREMENTS`.
fn names(result: &StatementResult) -> Vec<String> {
    result
        .rows()
        .into_iter()
        .filter_map(|row| match row.into_iter().next() {
            Some(tablepro_core::value::Value::Text(name)) => Some(name),
            _ => None,
        })
        .collect()
}

/// A read's rows kept to `limit`, with one row over the limit read to tell
/// a cut result from a whole one.
fn collect(result: StatementResult, limit: RowLimit) -> QueryResult {
    let columns = result.columns();
    let mut rows = result.rows();
    let kept = usize::try_from(limit.get()).unwrap_or(usize::MAX);
    let truncated = rows.len() > kept;
    rows.truncate(kept);
    QueryResult::new(columns, rows).truncated(truncated)
}

/// Every row of a read into a sink, in batches, kept to `limit` where one
/// is given.
async fn emit(result: StatementResult, limit: Option<RowLimit>, sink: &mut dyn ResultSink) -> Result<u64, DriverError> {
    let columns: Arc<[ResultColumn]> = result.columns().into();
    let rows = result.rows();
    let cap = limit.map(|limit| usize::try_from(limit.get()).unwrap_or(usize::MAX));
    let more = cap.is_some_and(|cap| rows.len() > cap);
    let mut emitter = ReadEmitter::new(sink);
    emitter.start(columns).await?;
    for row in rows.into_iter().take(cap.unwrap_or(usize::MAX)) {
        emitter.row(row).await?;
    }
    emitter.finish_with(more).await?;
    Ok(emitter.rows())
}

#[async_trait]
impl Connection for InfluxConnection {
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
        self.read(self.statement_bounded(options), |endpoint| async move {
            let result = endpoint.run("", "SHOW DATABASES").await?.first()?;
            Ok(names(&result)
                .into_iter()
                .map(|name| SchemaInfo {
                    is_system: name.starts_with('_'),
                    is_default: false,
                    name,
                })
                .collect())
        })
        .await
    }

    async fn list_objects(&self, scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        let databases = match scope {
            ObjectScope::Schema(name) => vec![name.clone()],
            // No single database is the default on InfluxDB, so nothing
            // lists until a database is chosen.
            ObjectScope::DefaultSchema => Vec::new(),
            ObjectScope::AllSchemas => Vec::new(),
        };
        let all = matches!(scope, ObjectScope::AllSchemas);
        self.read(self.statement_bounded(options), move |endpoint| async move {
            let databases = match all {
                true => names(&endpoint.run("", "SHOW DATABASES").await?.first()?),
                false => databases,
            };
            let mut objects = Vec::new();
            for database in databases {
                let result = endpoint.run(&database, "SHOW MEASUREMENTS").await?.first()?;
                objects.extend(
                    names(&result)
                        .into_iter()
                        .map(|name| ObjectInfo::new(Some(database.clone()), name, ObjectKind::Table)),
                );
            }
            Ok(objects)
        })
        .await
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let table = table.clone();
        self.read(self.statement_bounded(options), move |endpoint| async move {
            let database = table.schema.clone().unwrap_or_default();
            let tags = endpoint
                .run(&database, &influxql::show_tag_keys(&table.name))
                .await?
                .first()?;
            let fields = endpoint
                .run(&database, &influxql::show_field_keys(&table.name))
                .await?
                .first()?;
            Ok(columns(&tags, &fields))
        })
        .await
    }

    // InfluxDB keeps no index, foreign key or dependent the catalog reads.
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
        let columns = self.fetch_columns(table, options).await?;
        Ok(TableDefinition {
            table: table.clone(),
            columns: columns
                .into_iter()
                .map(|info| ColumnDefinition::new(info, ColumnAttributes::default()))
                .collect(),
            primary_key: None,
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            inbound_foreign_keys: Vec::new(),
            source: None,
            options: None,
            partitioning: None,
            unseen: Vec::new(),
        })
    }

    /// A measurement has no stable key, so the grid reads it unordered and
    /// offers no row edit.
    async fn row_identity(&self, _table: &TableRef, _options: CallOptions) -> Result<RowIdentity, DriverError> {
        self.ensure_open()?;
        Ok(RowIdentity::Unordered)
    }

    async fn table_estimate(&self, _table: &TableRef, _options: CallOptions) -> Result<TableEstimate, DriverError> {
        self.ensure_open()?;
        Ok(TableEstimate {
            rows: RowCountEstimate::Unknown,
            heap_blocks: None,
        })
    }

    async fn query_bound(
        &self,
        statement: &Statement,
        limit: RowLimit,
        options: CallOptions,
    ) -> Result<QueryResult, DriverError> {
        let sql = statement.sql().to_owned();
        self.read(self.statement_bounded(options), move |endpoint| async move {
            let result = endpoint.run("", &sql).await?.first()?;
            Ok(collect(result, limit))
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
        let sql = statement.sql().to_owned();
        let options = self.statement_bounded(options);
        bridged_sink(sink, |mut relay| {
            self.read(options, move |endpoint| async move {
                let result = endpoint.run("", &sql).await?.first()?;
                emit(result, Some(limit), relay.as_mut()).await.map(|_| ())
            })
        })
        .await
    }

    async fn count_rows(&self, statement: &Statement, options: CallOptions) -> Result<u64, DriverError> {
        let sql = statement.sql().to_owned();
        self.read(self.statement_bounded(options), move |endpoint| async move {
            let result = endpoint.run("", &sql).await?.first()?;
            match result.rows().into_iter().next().and_then(|row| row.into_iter().next()) {
                Some(tablepro_core::value::Value::Int(count)) => {
                    u64::try_from(count).map_err(|_| DriverError::Protocol(format!("a row count of {count}")))
                }
                other => Err(DriverError::Protocol(format!("a row count read as {other:?}"))),
            }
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
        let sql = match read {
            ReadStatement::Generated(statement) => statement.sql().to_owned(),
            ReadStatement::User(sql) => sql.as_str().to_owned(),
        };
        self.read(options, move |endpoint| async move {
            let result = endpoint.run("", &sql).await?.first()?;
            emit(result, None, sink.as_mut()).await.map(StreamSummary::new)
        })
        .await
    }

    /// InfluxDB has no row-level write and line protocol carries no
    /// changed-row count, so grid saves are not offered.
    async fn write_batch(&self, _batch: &WriteBatch, _options: CallOptions) -> Result<WriteReport, DriverError> {
        self.ensure_open()?;
        if self.settings.read_only {
            return Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard));
        }
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::Tables,
        })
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
        let session = InfluxEditorSession::open(self.endpoint.clone(), self.settings.read_only, options, cancel);
        Ok(Arc::new(session))
    }

    async fn close(&self) -> Result<(), DriverError> {
        if !self.closed.swap(true, Ordering::SeqCst) {
            self.calls.shutdown().await;
        }
        Ok(())
    }
}

/// The columns of a measurement: `time`, then its tag keys, then its field
/// keys, each untyped so a cell keeps its own value's kind.
fn columns(tags: &StatementResult, fields: &StatementResult) -> Vec<ColumnInfo> {
    let mut columns = vec![column("time")];
    columns.extend(names(tags).into_iter().map(|name| column(&name)));
    // `SHOW FIELD KEYS` answers `fieldKey, fieldType`; only the key names
    // a column.
    for row in fields.rows() {
        if let Some(tablepro_core::value::Value::Text(name)) = row.into_iter().next() {
            columns.push(column(&name));
        }
    }
    columns
}

fn column(name: &str) -> ColumnInfo {
    ColumnInfo {
        name: name.to_owned(),
        column_type: ColumnType::untyped_text(""),
        nullable: true,
        primary_key: false,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: None,
    }
}
