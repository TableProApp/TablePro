use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_core::column::{ColumnDefault, ColumnInfo, ColumnType, ResultColumn, SqlExpression};
use tablepro_core::ddl::{InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{
    IndexInfo, ObjectInfo, ObjectKind, ObjectScope, RowCountEstimate, RowIdentity, SchemaInfo, TableEstimate, TableRef,
};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, CommitResolution, CommitToken, Connection, DriverError, EditorSession, EditorSessionOptions,
    ForeignKeyInfo, LinkState, LinkWatch, LoginTimeout, LossPhase, OwnedCalls, QueryResult, ReadStatement, ResultSink,
    RowLimit, ServerInfo, StreamSummary, UnsupportedFeature, WorkspaceSettings, WriteAtomicity, WriteBatch, WriteKind,
    WriteLedger, WriteReport, send_query_result,
};
use tablepro_net::http::{HttpCall, RequestStage};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::dialect::{SnowflakeDialect, quote_text};
use crate::editor_session::SnowflakeEditorSession;
use crate::endpoint::{Resultset, SnowflakeEndpoint};
use crate::value::decode;
use crate::write_batch;

/// A workspace's link to one Snowflake account. Every call runs on a
/// task of its own, over whichever pooled HTTP connection is free.
pub(crate) struct SnowflakeConnection {
    endpoint: Arc<SnowflakeEndpoint>,
    calls: OwnedCalls,
    settings: WorkspaceSettings,
    server: ServerInfo,
    dialect: Arc<SnowflakeDialect>,
    link: LinkWatch,
    closed: AtomicBool,
}

/// Dropping the request stops the client reading, and the run loop posts
/// the cancel endpoint so the server stops too. Nothing is left to
/// arrive late, so there is nothing to keep out of a pool.
pub(crate) struct RequestStop;

#[async_trait]
impl tablepro_core::EngineStop for RequestStop {
    fn delivery(&self) -> tablepro_core::StopDelivery {
        tablepro_core::StopDelivery::InBand
    }

    async fn stop(&self) -> Result<(), DriverError> {
        Ok(())
    }

    fn acknowledged(&self, _error: &DriverError) -> bool {
        false
    }
}

impl SnowflakeConnection {
    pub(crate) fn new(endpoint: Arc<SnowflakeEndpoint>, settings: WorkspaceSettings, server: ServerInfo) -> Self {
        Self {
            calls: OwnedCalls::new(endpoint.liveness().cancel_grace),
            endpoint,
            settings,
            server,
            dialect: Arc::new(SnowflakeDialect),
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

    /// The REST API has no statement timeout of its own that outlives a
    /// request, so the workspace's is a deadline the driver keeps.
    fn statement_bounded(&self, options: CallOptions) -> CallOptions {
        let bound = Instant::now() + self.settings.statement_timeout;
        let deadline = options.deadline().map_or(bound, |deadline| deadline.min(bound));
        CallOptions::new(Some(deadline), options.cancel().clone())
    }

    /// Run one statement on a task that outlives the caller and gather up
    /// to `row_cap` rows.
    async fn run_sql(
        &self,
        sql: String,
        row_cap: Option<u64>,
        stage: RequestStage,
        options: CallOptions,
    ) -> Result<Resultset, DriverError> {
        self.ensure_open()?;
        let deadline = options.deadline();
        let endpoint = self.endpoint.clone();
        let outcome = self
            .calls
            .run_read(
                options,
                HttpCall::new(),
                Arc::new(RequestStop),
                move |call, request| async move {
                    let body = endpoint.request(&sql, deadline);
                    let result = endpoint.run(stage, &body, row_cap, &request).await;
                    (call, result)
                },
            )
            .await;
        self.settle(outcome).await
    }

    /// Run a catalog query bounded to the statement timeout.
    async fn catalog(&self, sql: String, options: CallOptions) -> Result<Resultset, DriverError> {
        self.run_sql(sql, None, RequestStage::Statement, self.statement_bounded(options))
            .await
    }

    /// Decide whether a failed call means the link itself is gone, as
    /// libSQL's connection does: a request of its own answers within the
    /// cancel grace, or the route is dead.
    async fn settle<T>(&self, outcome: Result<T, DriverError>) -> Result<T, DriverError> {
        let error = match outcome {
            Ok(value) => return Ok(value),
            Err(error) => self.endpoint.explain(error).await,
        };
        if !error.cause().suspects_link(LoginTimeout::SaysNothing) {
            return Err(error);
        }
        let checked = self.endpoint.check(self.endpoint.liveness().cancel_grace).await;
        let lost = checked.is_err_and(|failure| failure.means_link_lost());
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

#[async_trait]
impl Connection for SnowflakeConnection {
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
        let result = self
            .catalog(
                "SELECT SCHEMA_NAME, SCHEMA_NAME = CURRENT_SCHEMA() \
                 FROM INFORMATION_SCHEMA.SCHEMATA ORDER BY SCHEMA_NAME"
                    .to_owned(),
                options,
            )
            .await?;
        Ok(result
            .rows
            .into_iter()
            .filter_map(|row| {
                let name = text_at(&row, 0)?;
                let is_default = truthy(text_at(&row, 1).as_deref());
                let is_system = name == "INFORMATION_SCHEMA";
                Some(SchemaInfo {
                    is_default,
                    is_system,
                    name,
                })
            })
            .collect())
    }

    async fn list_objects(&self, scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        let filter = match scope {
            ObjectScope::DefaultSchema => " WHERE TABLE_SCHEMA = CURRENT_SCHEMA()".to_owned(),
            ObjectScope::Schema(schema) => format!(" WHERE TABLE_SCHEMA = {}", quote_text(schema)),
            ObjectScope::AllSchemas => " WHERE TABLE_SCHEMA <> 'INFORMATION_SCHEMA'".to_owned(),
        };
        let sql = format!(
            "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE FROM INFORMATION_SCHEMA.TABLES{filter} \
             ORDER BY TABLE_SCHEMA, TABLE_NAME"
        );
        let result = self.catalog(sql, options).await?;
        Ok(result
            .rows
            .into_iter()
            .filter_map(|row| {
                let schema = text_at(&row, 0)?;
                let name = text_at(&row, 1)?;
                let kind = match text_at(&row, 2)?.as_str() {
                    "BASE TABLE" => ObjectKind::Table,
                    "VIEW" => ObjectKind::View,
                    "MATERIALIZED VIEW" => ObjectKind::MaterializedView,
                    _ => return None,
                };
                Some(ObjectInfo::new(Some(schema), name, kind))
            })
            .collect())
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let schema = match table.schema.as_deref().filter(|schema| !schema.is_empty()) {
            Some(schema) => quote_text(schema),
            None => "CURRENT_SCHEMA()".to_owned(),
        };
        let sql = format!(
            "SELECT COLUMN_NAME, DATA_TYPE, IS_NULLABLE, COLUMN_DEFAULT \
             FROM INFORMATION_SCHEMA.COLUMNS WHERE TABLE_SCHEMA = {schema} AND TABLE_NAME = {} \
             ORDER BY ORDINAL_POSITION",
            quote_text(&table.name)
        );
        let result = self.catalog(sql, options).await?;
        Ok(result
            .rows
            .into_iter()
            .filter_map(|row| {
                Some(ColumnInfo {
                    name: text_at(&row, 0)?,
                    column_type: ColumnType::untyped_text(text_at(&row, 1).unwrap_or_default()),
                    nullable: text_at(&row, 2).as_deref() == Some("YES"),
                    primary_key: false,
                    is_auto_increment: false,
                    is_generated: false,
                    partition_scoped: false,
                    default: column_default(text_at(&row, 3)),
                    comment: None,
                })
            })
            .collect())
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
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<TableDefinition, DriverError> {
        // The structure tab is not wired for Snowflake yet (the dialect
        // returns no DdlDialect), so the definition is not read.
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::Tables,
        })
    }

    async fn row_identity(&self, _table: &TableRef, _options: CallOptions) -> Result<RowIdentity, DriverError> {
        // Snowflake enforces no keys, so a row has no engine address to
        // page or re-find by.
        Ok(RowIdentity::Unordered)
    }

    async fn table_estimate(&self, table: &TableRef, options: CallOptions) -> Result<TableEstimate, DriverError> {
        let schema = match table.schema.as_deref().filter(|schema| !schema.is_empty()) {
            Some(schema) => quote_text(schema),
            None => "CURRENT_SCHEMA()".to_owned(),
        };
        let sql = format!(
            "SELECT ROW_COUNT FROM INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA = {schema} AND TABLE_NAME = {}",
            quote_text(&table.name)
        );
        let result = self.catalog(sql, options).await?;
        let rows = result
            .rows
            .into_iter()
            .next()
            .and_then(|row| text_at(&row, 0))
            .and_then(|count| count.parse().ok())
            .map_or(RowCountEstimate::Unknown, RowCountEstimate::Approximate);
        Ok(TableEstimate {
            rows,
            heap_blocks: None,
        })
    }

    async fn stream_bound(
        &self,
        statement: &Statement,
        limit: RowLimit,
        sink: &mut dyn ResultSink,
        options: CallOptions,
    ) -> Result<(), DriverError> {
        // One more than the limit tells us the result was cut.
        let result = self
            .run_sql(
                statement.sql().to_owned(),
                Some(limit.get() + 1),
                RequestStage::Statement,
                options,
            )
            .await?;
        send_query_result(query_result(result, Some(limit)), sink).await
    }

    async fn count_rows(&self, statement: &Statement, options: CallOptions) -> Result<u64, DriverError> {
        let result = self
            .run_sql(statement.sql().to_owned(), Some(1), RequestStage::Statement, options)
            .await?;
        result
            .rows
            .into_iter()
            .next()
            .and_then(|row| row.into_iter().next().flatten())
            .and_then(|count| count.parse().ok())
            .ok_or_else(|| DriverError::Protocol("the count returned no integer".to_owned()))
    }

    async fn stream_read(
        &self,
        _read: &ReadStatement,
        _sink: Box<dyn ResultSink>,
        _options: CallOptions,
    ) -> Result<StreamSummary, DriverError> {
        // Unbounded export is a follow-up: the REST API returns a result
        // in partitions, which the first pass reads only up to a limit.
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::SqlDump,
        })
    }

    async fn write_batch(&self, batch: &WriteBatch, options: CallOptions) -> Result<WriteReport, DriverError> {
        self.ensure_open()?;
        write_batch::precheck(batch, self.settings.read_only)?;
        if batch.is_empty() {
            return Ok(WriteReport::default());
        }
        // Row changes run under the statement timeout. A schema or
        // database change runs as long as it takes.
        let options = match batch.kind {
            WriteKind::RowChanges => self.statement_bounded(options),
            WriteKind::SchemaChanges | WriteKind::DatabaseChanges => options,
        };
        let deadline = options.deadline();
        let ledger = Arc::new(WriteLedger::new(WriteAtomicity::StatementByStatement));
        let endpoint = self.endpoint.clone();
        let batch = batch.clone();
        let recorded = ledger.clone();
        let outcome = self
            .calls
            .run_write(
                options,
                HttpCall::new(),
                Arc::new(RequestStop),
                ledger,
                move |call, request| async move {
                    let result = write_batch::perform(&endpoint, &batch, &recorded, deadline, &request).await;
                    (call, result)
                },
            )
            .await;
        self.settle(outcome).await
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
            SnowflakeEditorSession::open(self.endpoint.clone(), options, self.settings.read_only, cancel).await?;
        Ok(Arc::new(session))
    }

    async fn close(&self) -> Result<(), DriverError> {
        if !self.closed.swap(true, Ordering::SeqCst) {
            self.calls.shutdown().await;
        }
        Ok(())
    }
}

/// Build a `QueryResult`, keeping at most `limit` rows and marking it
/// truncated when the read returned more.
pub(crate) fn query_result(result: Resultset, limit: Option<RowLimit>) -> QueryResult {
    let Resultset { columns, mut rows } = result;
    let truncated = limit.is_some_and(|limit| u64::try_from(rows.len()).is_ok_and(|read| read > limit.get()));
    if let Some(limit) = limit
        && let Ok(keep) = usize::try_from(limit.get())
    {
        rows.truncate(keep);
    }
    let result_columns: Vec<ResultColumn> = columns
        .iter()
        .map(|column| ResultColumn::new(column.name.clone(), ColumnType::untyped_text(column.kind.clone())))
        .collect();
    let decoded: Vec<Vec<_>> = rows
        .into_iter()
        .map(|row| {
            columns
                .iter()
                .enumerate()
                .map(|(index, column)| decode(row.get(index).cloned().flatten(), column))
                .collect()
        })
        .collect();
    QueryResult::new(result_columns, decoded).truncated(truncated)
}

fn column_default(text: Option<String>) -> ColumnDefault {
    match text.map(|text| text.trim().to_owned()).filter(|text| !text.is_empty()) {
        Some(text) => ColumnDefault::Expression(SqlExpression::from_catalog_text(text)),
        None => ColumnDefault::None,
    }
}

fn text_at(row: &[Option<String>], index: usize) -> Option<String> {
    row.get(index).cloned().flatten()
}

fn truthy(text: Option<&str>) -> bool {
    matches!(text, Some("true" | "TRUE" | "1"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_past_the_limit_is_cut_and_marked() {
        let result = Resultset {
            columns: vec![crate::rest::RowType {
                name: "n".to_owned(),
                kind: "fixed".to_owned(),
                scale: Some(0),
            }],
            rows: vec![
                vec![Some("1".to_owned())],
                vec![Some("2".to_owned())],
                vec![Some("3".to_owned())],
            ],
        };

        let query = query_result(result, Some(RowLimit::new(2).unwrap()));
        assert_eq!(query.row_count(), 2);
        assert_eq!(query.cell(0, 0), Some(&tablepro_core::value::Value::Int(1)));
        assert_eq!(query.cell(1, 0), Some(&tablepro_core::value::Value::Int(2)));
        assert_eq!(query.cell(2, 0), None);
    }

    #[test]
    fn a_default_is_a_server_expression() {
        assert_eq!(column_default(None), ColumnDefault::None);
        assert_eq!(column_default(Some("  ".to_owned())), ColumnDefault::None);
        assert!(matches!(
            column_default(Some("0".to_owned())),
            ColumnDefault::Expression(_)
        ));
    }
}
