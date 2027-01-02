use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_core::ddl::ColumnAttributes;
use tablepro_core::ddl::{ColumnDefinition, InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{
    ObjectInfo, ObjectScope, RowCountEstimate, RowIdentity, SchemaInfo, TableEstimate, TableRef,
};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, ColumnInfo, CommitResolution, CommitToken, Connection, DriverError, EditorSession,
    EditorSessionOptions, EngineStop, ForeignKeyInfo, IndexInfo, LinkState, LinkWatch, LoginTimeout, LossPhase,
    OwnedCalls, QueryResult, ReadOnlyRefusal, ReadStatement, ResultSink, RowLimit, ServerInfo, StopDelivery,
    StopReason, StreamSummary, TimeoutPhase, WorkspaceSettings, WriteBatch, WriteReport, bridged_sink,
};
use tablepro_net::http::{HttpCall, RequestStage};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::catalog;
use crate::dialect::CloudflareR2SqlDialect;
use crate::editor_session::R2SqlEditorSession;
use crate::endpoint::{R2SqlEndpoint, SHOW_NAMESPACES};
use crate::result;

/// A workspace's link to one bucket's R2 SQL endpoint. Every call is one
/// HTTP request over a pooled connection.
pub(crate) struct R2SqlConnection {
    endpoint: Arc<R2SqlEndpoint>,
    calls: OwnedCalls,
    settings: WorkspaceSettings,
    server: ServerInfo,
    dialect: Arc<CloudflareR2SqlDialect>,
    link: LinkWatch,
    closed: AtomicBool,
}

/// The API has no cancel, so dropping the request is the stop: the HTTP
/// connection closes and nothing arrives late.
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

impl R2SqlConnection {
    pub(crate) fn new(endpoint: Arc<R2SqlEndpoint>, settings: WorkspaceSettings) -> Self {
        Self {
            calls: OwnedCalls::new(endpoint.liveness().cancel_grace),
            endpoint,
            settings,
            // The API names no version.
            server: ServerInfo::new("Cloudflare R2 SQL", "", 0, 0, 0),
            dialect: Arc::new(CloudflareR2SqlDialect),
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

    /// The API has no statement timeout, so the workspace's is a deadline
    /// the driver keeps.
    fn statement_bounded(&self, options: CallOptions) -> CallOptions {
        let bound = Instant::now() + self.settings.statement_timeout;
        let deadline = options.deadline().map_or(bound, |deadline| deadline.min(bound));
        CallOptions::new(Some(deadline), options.cancel().clone())
    }

    /// Run one read on a task that outlives the caller. A stop drops the
    /// request.
    async fn read<T, W, Fut>(&self, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(Arc<R2SqlEndpoint>) -> Fut + Send + 'static,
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

    /// Decide whether a failed call means the link is gone: a fresh
    /// request answers within the cancel grace, or the route is dead.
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
impl Connection for R2SqlConnection {
    fn server_info(&self) -> &ServerInfo {
        &self.server
    }

    fn dialect(&self) -> Arc<dyn SqlDialect> {
        self.dialect.clone()
    }

    fn read_only(&self) -> bool {
        // The engine has no writes, so a connection is read-only whatever
        // the workspace asked for.
        true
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
        self.read(self.statement_bounded(options), move |endpoint| async move {
            let body = endpoint.run(RequestStage::Statement, SHOW_NAMESPACES).await?;
            catalog::list_schemas(&body)
        })
        .await
    }

    async fn list_objects(&self, scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        let scope = scope.clone();
        let dialect = self.dialect.clone();
        self.read(self.statement_bounded(options), move |endpoint| async move {
            match scope {
                // R2 SQL has no default namespace, so the sidebar lists
                // namespaces first and asks for each one's tables.
                ObjectScope::DefaultSchema => Ok(Vec::new()),
                ObjectScope::Schema(namespace) => tables_in(&endpoint, &dialect, &namespace).await,
                ObjectScope::AllSchemas => {
                    let namespaces =
                        catalog::list_schemas(&endpoint.run(RequestStage::Statement, SHOW_NAMESPACES).await?)?;
                    let mut objects = Vec::new();
                    for namespace in namespaces {
                        objects.extend(tables_in(&endpoint, &dialect, &namespace.name).await?);
                    }
                    Ok(objects)
                }
            }
        })
        .await
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let table = table.clone();
        let dialect = self.dialect.clone();
        self.read(self.statement_bounded(options), move |endpoint| async move {
            let body = endpoint
                .run(RequestStage::Statement, &describe(&dialect, &table))
                .await?;
            catalog::columns(&body)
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
            // The engine has no DDL, so TablePro cannot restate the table.
            source: None,
            options: None,
            partitioning: None,
            unseen: Vec::new(),
        })
    }

    async fn row_identity(&self, _table: &TableRef, _options: CallOptions) -> Result<RowIdentity, DriverError> {
        // R2 SQL exposes no primary key, so a row has no address and the
        // grid is read-only.
        Ok(RowIdentity::Unordered)
    }

    async fn table_estimate(&self, _table: &TableRef, _options: CallOptions) -> Result<TableEstimate, DriverError> {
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
        let statement = statement.clone();
        self.read(self.statement_bounded(options), move |endpoint| async move {
            let body = endpoint.run(RequestStage::Statement, statement.sql()).await?;
            result::to_query_result(body, limit)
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
        let statement = statement.clone();
        let options = self.statement_bounded(options);
        bridged_sink(sink, |mut relay| {
            self.read(options, move |endpoint| async move {
                let body = endpoint.run(RequestStage::Statement, statement.sql()).await?;
                result::stream_bound(body, limit, relay.as_mut()).await
            })
        })
        .await
    }

    async fn count_rows(&self, statement: &Statement, options: CallOptions) -> Result<u64, DriverError> {
        let statement = statement.clone();
        self.read(self.statement_bounded(options), move |endpoint| async move {
            let body = endpoint.run(RequestStage::Statement, statement.sql()).await?;
            result::count(&body)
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
            ReadStatement::User(user) => user.as_str().to_owned(),
        };
        self.read(options, move |endpoint| async move {
            let body = endpoint.run(RequestStage::Statement, &sql).await?;
            result::stream_read(body, sink.as_mut()).await
        })
        .await
    }

    /// The engine has no writes, so a save is refused before anything is
    /// sent.
    async fn write_batch(&self, _batch: &WriteBatch, _options: CallOptions) -> Result<WriteReport, DriverError> {
        self.ensure_open()?;
        Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard))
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
        let session = R2SqlEditorSession::open(self.endpoint.clone(), self.settings, options);
        Ok(Arc::new(session))
    }

    async fn close(&self) -> Result<(), DriverError> {
        if !self.closed.swap(true, Ordering::SeqCst) {
            self.calls.shutdown().await;
        }
        Ok(())
    }
}

async fn tables_in(
    endpoint: &Arc<R2SqlEndpoint>,
    dialect: &CloudflareR2SqlDialect,
    namespace: &str,
) -> Result<Vec<ObjectInfo>, DriverError> {
    let sql = format!("SHOW TABLES IN {}", dialect.quote_identifier(namespace));
    let body = endpoint.run(RequestStage::Statement, &sql).await?;
    catalog::list_tables(&body, namespace)
}

fn describe(dialect: &CloudflareR2SqlDialect, table: &TableRef) -> String {
    match &table.schema {
        Some(schema) => format!(
            "DESCRIBE {}.{}",
            dialect.quote_identifier(schema),
            dialect.quote_identifier(&table.name)
        ),
        None => format!("DESCRIBE {}", dialect.quote_identifier(&table.name)),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_qualifies_the_namespace_and_table() {
        let table = TableRef {
            schema: Some("sales".to_owned()),
            name: "orders".to_owned(),
        };

        assert_eq!(
            describe(&CloudflareR2SqlDialect, &table),
            "DESCRIBE \"sales\".\"orders\""
        );
    }

    #[test]
    fn a_deadline_becomes_a_statement_timeout() {
        assert!(matches!(
            stop_cause(Some(StopReason::DeadlineElapsed)),
            DriverError::Timeout {
                phase: TimeoutPhase::Statement,
                ..
            }
        ));
    }
}
