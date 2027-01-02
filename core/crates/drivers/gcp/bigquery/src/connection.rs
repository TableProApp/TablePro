use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_core::column::ColumnDefault;
use tablepro_core::ddl::{ColumnAttributes, ColumnDefinition, InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{
    IndexInfo, ObjectInfo, ObjectKind, ObjectScope, RowCountEstimate, RowIdentity, SchemaInfo, TableEstimate, TableRef,
};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, ColumnInfo, CommitResolution, CommitToken, Connection, DriverError, EditorSession,
    EditorSessionOptions, EngineStop, ForeignKeyInfo, LinkState, LinkWatch, LossPhase, OwnedCalls, ReadStatement,
    ResultBatch, ResultEvent, ResultSink, RowLimit, ServerInfo, SinkFlow, StopDelivery, StopReason, StreamSummary,
    TimeoutPhase, Truncation, WorkspaceSettings, WriteBatch, WriteReport, bridged_sink,
};
use tablepro_net::http::HttpCall;
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::decode::{column_type, decode_row, is_nullable, result_columns};
use crate::dialect::BigQueryDialect;
use crate::editor_session::BigQueryEditorSession;
use crate::rest::{BigQueryApi, QueryRequest, QueryResponse};

/// A workspace's link to one BigQuery project. Every call runs on its own
/// HTTP request, over a pooled connection.
pub(crate) struct BigQueryConnection {
    api: Arc<BigQueryApi>,
    calls: OwnedCalls,
    settings: WorkspaceSettings,
    server: ServerInfo,
    dialect: Arc<BigQueryDialect>,
    link: LinkWatch,
    closed: AtomicBool,
}

/// jobs.query is one synchronous request. Dropping it stops the client
/// from waiting; cancelling the server-side job (jobs.cancel) needs the
/// job id and is a first-pass gap.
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

impl BigQueryConnection {
    pub(crate) fn new(api: Arc<BigQueryApi>, settings: WorkspaceSettings, grace: std::time::Duration) -> Self {
        Self {
            api,
            calls: OwnedCalls::new(grace),
            settings,
            server: ServerInfo::new("BigQuery", "v2", 2, 0, 0),
            dialect: Arc::new(BigQueryDialect),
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

    fn statement_bounded(&self, options: CallOptions) -> CallOptions {
        let bound = Instant::now() + self.settings.statement_timeout;
        let deadline = options.deadline().map_or(bound, |deadline| deadline.min(bound));
        CallOptions::new(Some(deadline), options.cancel().clone())
    }

    /// The server-side timeout one jobs.query waits, from the call's
    /// deadline. BigQuery answers `jobComplete: false` past it, which the
    /// first pass reports rather than polling the job.
    fn query_timeout_ms(&self, options: &CallOptions) -> u64 {
        let remaining = options
            .deadline()
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
            .unwrap_or(self.settings.statement_timeout);
        u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX).max(1_000)
    }

    /// Run one read on a task that outlives the caller.
    async fn read<T, W, Fut>(&self, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(Arc<BigQueryApi>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, DriverError>> + Send + 'static,
    {
        self.ensure_open()?;
        let api = self.api.clone();
        let outcome = self
            .calls
            .run_read(
                options,
                HttpCall::new(),
                Arc::new(RequestStop),
                move |call, request| async move {
                    let result = tokio::select! {
                        biased;
                        result = work(api) => result,
                        () = request.requested() => Err(stop_cause(request.reason())),
                    };
                    (call, result)
                },
            )
            .await;
        self.settle(outcome)
    }

    fn settle<T>(&self, outcome: Result<T, DriverError>) -> Result<T, DriverError> {
        if let Err(error) = &outcome
            && error.means_link_lost()
        {
            self.link.mark_lost();
        }
        outcome
    }
}

#[async_trait]
impl Connection for BigQueryConnection {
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

    /// Listing datasets is a free metadata call, so it proves the token
    /// without charging for a query.
    async fn probe(&self, options: CallOptions) -> Result<(), DriverError> {
        self.read(options, move |api| async move { api.list_datasets().await.map(|_| ()) })
            .await
    }

    async fn list_schemas(&self, options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.read(options, move |api| async move {
            let datasets = api.list_datasets().await?;
            Ok(datasets
                .datasets
                .into_iter()
                .map(|dataset| SchemaInfo {
                    name: dataset.reference.dataset_id,
                    is_default: false,
                    is_system: false,
                })
                .collect())
        })
        .await
    }

    async fn list_objects(&self, scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        let dataset = match scope {
            ObjectScope::Schema(name) => name.clone(),
            ObjectScope::DefaultSchema | ObjectScope::AllSchemas => {
                // A project has no default dataset, and listing every
                // dataset's tables is a first-pass gap.
                return Ok(Vec::new());
            }
        };
        self.read(options, move |api| async move {
            let tables = api.list_tables(&dataset).await?;
            Ok(tables
                .tables
                .into_iter()
                .map(|table| {
                    let kind = match table.table_type.as_deref() {
                        Some("VIEW") => ObjectKind::View,
                        Some("MATERIALIZED_VIEW") => ObjectKind::MaterializedView,
                        _ => ObjectKind::Table,
                    };
                    ObjectInfo::new(Some(dataset.clone()), table.reference.table_id, kind)
                })
                .collect())
        })
        .await
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let table = table.clone();
        self.read(options, move |api| async move {
            let dataset = table.schema.clone().unwrap_or_default();
            let fetched = api.get_table(&dataset, &table.name).await?;
            let schema = fetched.schema.unwrap_or_default();
            Ok(schema
                .fields
                .iter()
                .map(|field| ColumnInfo {
                    name: field.name.clone(),
                    column_type: column_type(field),
                    nullable: is_nullable(field),
                    primary_key: false,
                    is_auto_increment: false,
                    is_generated: false,
                    partition_scoped: false,
                    default: ColumnDefault::None,
                    comment: None,
                })
                .collect())
        })
        .await
    }

    async fn fetch_indexes(&self, _table: &TableRef, _options: CallOptions) -> Result<Vec<IndexInfo>, DriverError> {
        Ok(Vec::new())
    }

    async fn fetch_foreign_keys(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<Vec<ForeignKeyInfo>, DriverError> {
        Ok(Vec::new())
    }

    async fn fetch_outbound_foreign_keys(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<Vec<OutboundForeignKey>, DriverError> {
        Ok(Vec::new())
    }

    async fn fetch_inbound_foreign_keys(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<Vec<InboundForeignKey>, DriverError> {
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

    /// BigQuery names no row uniquely, so the grid is read-only.
    async fn row_identity(&self, _table: &TableRef, _options: CallOptions) -> Result<RowIdentity, DriverError> {
        Ok(RowIdentity::Unordered)
    }

    async fn table_estimate(&self, table: &TableRef, options: CallOptions) -> Result<TableEstimate, DriverError> {
        let table = table.clone();
        self.read(options, move |api| async move {
            let dataset = table.schema.clone().unwrap_or_default();
            let fetched = api.get_table(&dataset, &table.name).await?;
            let rows = fetched
                .num_rows
                .and_then(|count| count.parse::<u64>().ok())
                .map_or(RowCountEstimate::Unknown, RowCountEstimate::Exact);
            Ok(TableEstimate {
                rows,
                heap_blocks: None,
            })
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
        let timeout_ms = self.query_timeout_ms(&options);
        bridged_sink(sink, |mut relay| {
            self.read(options, move |api| async move {
                let response = run_query(&api, sql, Some(limit), timeout_ms).await?;
                emit(response, Some(limit), relay.as_mut()).await
            })
        })
        .await
    }

    async fn count_rows(&self, statement: &Statement, options: CallOptions) -> Result<u64, DriverError> {
        let sql = format!("SELECT COUNT(*) AS n FROM (\n{}\n)", statement.sql());
        let options = self.statement_bounded(options);
        let timeout_ms = self.query_timeout_ms(&options);
        self.read(options, move |api| async move {
            let response = run_query(&api, sql, None, timeout_ms).await?;
            let count = response
                .rows
                .and_then(|rows| rows.into_iter().next())
                .and_then(|row| row.f.into_iter().next())
                .and_then(|cell| match cell.v {
                    serde_json::Value::String(text) => text.parse::<u64>().ok(),
                    _ => None,
                })
                .ok_or_else(|| DriverError::Protocol("COUNT(*) returned no value".to_owned()))?;
            Ok(count)
        })
        .await
    }

    /// An export reads every row on a request of its own, so only the
    /// caller's bounds hold. First pass reads one result page; pagination
    /// by `pageToken` is a gap.
    async fn stream_read(
        &self,
        read: &ReadStatement,
        mut sink: Box<dyn ResultSink>,
        options: CallOptions,
    ) -> Result<StreamSummary, DriverError> {
        let sql = match read {
            ReadStatement::Generated(statement) => statement.sql().to_owned(),
            ReadStatement::User(user) => user.as_str().to_owned(),
        };
        let timeout_ms = self.query_timeout_ms(&options);
        self.read(options, move |api| async move {
            let response = run_query(&api, sql, None, timeout_ms).await?;
            let total = response.total_rows.as_ref().and_then(|count| count.parse::<u64>().ok());
            emit(response, None, sink.as_mut()).await?;
            Ok(StreamSummary {
                rows: total.unwrap_or(0),
            })
        })
        .await
    }

    /// First pass does not write rows to BigQuery.
    async fn write_batch(&self, _batch: &WriteBatch, _options: CallOptions) -> Result<WriteReport, DriverError> {
        Err(DriverError::server("the BigQuery driver does not write rows yet"))
    }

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
        _cancel: CancellationToken,
    ) -> Result<Arc<dyn EditorSession>, DriverError> {
        self.ensure_open()?;
        Ok(BigQueryEditorSession::open(self.api.clone(), self.settings, options))
    }

    async fn close(&self) -> Result<(), DriverError> {
        if self.closed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        self.calls.shutdown().await;
        Ok(())
    }
}

/// Run one jobs.query, asking for one row past `limit` so truncation is
/// known. A query that did not finish within the server timeout is
/// reported rather than polled.
pub(crate) async fn run_query(
    api: &BigQueryApi,
    query: String,
    limit: Option<RowLimit>,
    timeout_ms: u64,
) -> Result<QueryResponse, DriverError> {
    let max_results = limit.map_or(RowLimit::LARGEST.get(), |limit| limit.get().saturating_add(1));
    let response = api
        .query(&QueryRequest {
            query,
            use_legacy_sql: false,
            max_results,
            timeout_ms,
        })
        .await?;
    if !response.job_complete {
        return Err(DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: false,
        });
    }
    Ok(response)
}

/// Push a response's columns and rows to `sink`, cutting at `limit`.
pub(crate) async fn emit(
    response: QueryResponse,
    limit: Option<RowLimit>,
    sink: &mut dyn ResultSink,
) -> Result<(), DriverError> {
    let schema = response.schema.unwrap_or_default();
    let columns = result_columns(&schema);
    let width = columns.len();
    if sink.accept(ResultEvent::ResultSetStarted { columns }).await == SinkFlow::ConsumerGone {
        return Err(DriverError::Cancelled);
    }
    let mut rows: Vec<Vec<_>> = response
        .rows
        .unwrap_or_default()
        .into_iter()
        .map(|row| decode_row(row, width))
        .collect();
    let cap = limit.map(RowLimit::get);
    let truncation = match cap {
        Some(cap) if rows.len() as u64 > cap => {
            rows.truncate(cap as usize);
            Truncation::ReadPastLimit
        }
        _ => Truncation::Complete,
    };
    let retained = rows.len() as u64;
    if retained > 0
        && sink
            .accept(ResultEvent::Rows(ResultBatch::with_rows(width, rows)))
            .await
            == SinkFlow::ConsumerGone
    {
        return Err(DriverError::Cancelled);
    }
    if truncation == Truncation::ReadPastLimit {
        let _ = sink.accept(ResultEvent::RowLimitReached { retained }).await;
    }
    let total_rows = response.total_rows.as_ref().and_then(|count| count.parse::<u64>().ok());
    sink.accept(ResultEvent::ResultSetFinished {
        retained,
        total_rows,
        truncation,
    })
    .await;
    Ok(())
}
