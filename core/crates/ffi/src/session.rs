use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use tablepro_core::browse::{
    ExportFields, ExportRequest, PageRequest, PagingMode, SortKey, build_count, build_page, build_view_sql,
    paging_mode, stream_page,
};
use tablepro_core::dialect::DatabaseLayout;
use tablepro_core::filter::FilterSet;
use tablepro_core::meta::{ObjectInfo, ObjectScope, PagePosition, RowCountEstimate, RowIdentity, TableInfo, TableRef};
use tablepro_core::sql_syntax::completion::CatalogAnswer;
use tablepro_core::sql_syntax::{SortReference, sort_reference, with_order_by};
use tablepro_core::{
    ByteLimit, ByteLimitSink, CallOptions, ColumnInfo, ConnectionWarning, DriverError, EditorSession,
    EditorSessionOptions, FileEndpoint, LossPhase, ResultEvent, ResultSink, ServerInfo, SinkFlow,
};
use tablepro_session::completion::read_catalog;
use tablepro_session::runtime::{Tasks, catch_panic};
use tablepro_session::{
    FailureCause, MonitorSignal, OperationError, OperationKind, Reachability, Session, SessionHealth,
};
use tablepro_storage::SavedQueries;
use tablepro_storage::saved_queries::{SavedQuery, offered_snippets};
use tokio_util::sync::CancellationToken;

use crate::cancel_token::{CancelToken, token};
use crate::catalog::{ColumnEntry, ObjectEntry, ObjectKindTag, ObjectScopeArg, SchemaEntry, TableName};
use crate::completion::{CompletionList, CompletionRequest, catalog_home};
use crate::definition::ObjectSource;
use crate::editor::QueryEditor;
use crate::error::{CoreError, ErrorInfo};
use crate::filter::{self, FilterChoices, TableFilterArg};
use crate::key_read::KeyReader;
use crate::library::SafeModeTag;
use crate::plan::ExplainVariantInfo;
use crate::results::{GridCopy, ResultSet, copy_as_insert, copy_as_values, copy_in_clause};
use crate::row_edits::TableEditor;
use crate::run::{QueryRun, RunListener, RunOutcome, RunSink, RunState, TransactionStateTag};
use crate::runtime::on_runtime;
use crate::safe_mode_gate::{self, RunGate};
use crate::saved_queries::SavedQueryStore;
use crate::script::{self, ScriptPlanInfo};
use crate::statement_at::{self, StatementSpan};
use crate::structure::{self, TableStructure};
use crate::syntax::SqlGrammarTag;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ColumnSort {
    pub column: u32,
    pub ascending: bool,
}

// Row-address columns may follow the visible ones. An engine that pages on the server reads a page by an offset only
// through the rows before it, so it says it cannot seek, and its next page resumes from where this one stopped.
#[derive(uniffi::Object)]
pub struct TablePageRead {
    run: Arc<QueryRun>,
    visible_columns: u32,
    can_seek: bool,
    view_sql: Option<String>,
    next: Arc<Mutex<Option<PagePosition>>>,
}

#[uniffi::export]
impl TablePageRead {
    pub fn run(&self) -> Arc<QueryRun> {
        self.run.clone()
    }

    pub fn visible_columns(&self) -> u32 {
        self.visible_columns
    }

    pub fn can_seek(&self) -> bool {
        self.can_seek
    }

    // Where the server stopped this page, set before the run finishes. None for an engine that seeks, or at the end.
    pub fn next_page(&self) -> Option<Arc<PageResume>> {
        self.next
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .map(|position| Arc::new(PageResume { position }))
    }

    // The query the table view stands for: every row its filter and sort select, with no row window and the
    // filter's values written in, for a share link or the editor. None when the engine cannot write it that way.
    pub fn view_sql(&self) -> Option<String> {
        self.view_sql.clone()
    }
}

// The paging state a server handed back with a page, which only the same table, sort, filter and size read again.
#[derive(uniffi::Object)]
pub struct PageResume {
    position: PagePosition,
}

impl std::fmt::Debug for PageResume {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageResume").field("position", &self.position).finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DatabaseLayoutTag {
    // One database a connection reaches, such as a file.
    Single,
    // The server's databases are the schemas the catalog lists.
    AsSchemas,
    // Each database holds schemas, or Redis's keys, of its own, and a connection's catalog describes the one it opened.
    WithSchemas,
}

impl From<DatabaseLayout> for DatabaseLayoutTag {
    fn from(layout: DatabaseLayout) -> Self {
        match layout {
            DatabaseLayout::Single => Self::Single,
            DatabaseLayout::AsSchemas => Self::AsSchemas,
            DatabaseLayout::WithSchemas => Self::WithSchemas,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionWarningTag {
    // The file is not encrypted, so the key given for it protects nothing.
    EncryptionKeyNotUsed,
    // The server took the connection without TLS, which the mode allows.
    TlsNotUsed,
    // None where the server gave no number.
    PasswordExpires { days: Option<u32> },
}

impl From<ConnectionWarning> for ConnectionWarningTag {
    fn from(warning: ConnectionWarning) -> Self {
        match warning {
            ConnectionWarning::EncryptionKeyNotUsed => Self::EncryptionKeyNotUsed,
            ConnectionWarning::TlsNotUsed => Self::TlsNotUsed,
            ConnectionWarning::PasswordExpires { days } => Self::PasswordExpires { days },
        }
    }
}

impl std::fmt::Debug for TablePageRead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TablePageRead")
            .field("visible_columns", &self.visible_columns)
            .field("can_seek", &self.can_seek)
            .finish_non_exhaustive()
    }
}

// The engine's own idea of a table's rows, read from its statistics with no scan. Exact where it keeps the count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RowEstimate {
    Exact { rows: u64 },
    Approximate { rows: u64 },
    // No statistics for the table, as SQLite before ANALYZE.
    Unknown,
}

// What the engine keeps about a table besides its rows: each figure None where it keeps none or the login cannot read it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TableInfoRecord {
    pub rows: RowEstimate,
    pub comment: Option<String>,
    pub data_bytes: Option<u64>,
    pub index_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

impl TableInfoRecord {
    pub(crate) fn new(rows: RowCountEstimate, info: TableInfo) -> Self {
        Self {
            rows: rows.into(),
            comment: info.comment,
            data_bytes: info.data_bytes,
            index_bytes: info.index_bytes,
            total_bytes: info.total_bytes,
        }
    }
}

impl From<RowCountEstimate> for RowEstimate {
    fn from(estimate: RowCountEstimate) -> Self {
        match estimate {
            RowCountEstimate::Exact(rows) => Self::Exact { rows },
            RowCountEstimate::Approximate(rows) => Self::Approximate { rows },
            RowCountEstimate::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ServerKind {
    Server,
    // The engine runs in this process, as SQLite and a DuckDB file do, so the version is the library's.
    Library,
}

// The server a session reached, as a person reads it: the product and its release, with the full report when it
// says more than the release. The version is None when the server did not say.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerIdentity {
    pub product: String,
    pub version: Option<String>,
    pub report: Option<String>,
    pub kind: ServerKind,
}

impl From<&ServerInfo> for ServerIdentity {
    fn from(server: &ServerInfo) -> Self {
        Self {
            product: server.product.clone(),
            version: Some(server.release.clone()).filter(|release| !release.trim().is_empty()),
            report: server.report().map(str::to_owned),
            kind: match server.in_process {
                true => ServerKind::Library,
                false => ServerKind::Server,
            },
        }
    }
}

// How the session's connection is doing. A reconnect replaces it on its own; a failed one waits for reconnect().
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SessionHealthTag {
    Online,
    Reconnecting {
        attempt: u32,
    },
    // The server is unreachable; it is checked again on a long timer.
    Offline,
    Failed {
        cause: FailureCauseTag,
        reason: Option<Box<ErrorInfo>>,
    },
}

impl SessionHealthTag {
    // The reason a failure carries is read again on each call, so it does not tell two states apart.
    fn same_state(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Failed { cause, .. }, Self::Failed { cause: seen, .. }) => cause == seen,
            _ => self == other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FailureCauseTag {
    Authentication,
    Tls,
    Configuration,
    HostKey,
}

// Each catalog level is read when first asked for and shared by every caller.
#[derive(uniffi::Object)]
pub struct DatabaseSession {
    session: Arc<Session>,
    tasks: Tasks,
}

impl DatabaseSession {
    pub(crate) fn new(session: Arc<Session>, tasks: Tasks) -> Self {
        Self { session, tasks }
    }
}

#[uniffi::export]
impl DatabaseSession {
    pub fn id(&self) -> String {
        self.session.id().to_string()
    }

    pub fn name(&self) -> String {
        self.session.metadata().name.clone()
    }

    pub fn driver_id(&self) -> String {
        self.session.metadata().driver_id.clone()
    }

    pub fn read_only(&self) -> bool {
        self.session.read_only()
    }

    // The file the session opened, which a connection edited since may no longer name. None for a server.
    pub fn file_path(&self) -> Option<String> {
        self.session.file().map(|file| file.path().display().to_string())
    }

    // Whether the session opened with access to files outside its database, whatever was saved since.
    pub fn allows_file_access(&self) -> bool {
        self.session.file().is_some_and(FileEndpoint::allows_file_access)
    }

    pub async fn schemas(&self, cancel: Option<Arc<CancelToken>>) -> Result<Vec<SchemaEntry>, CoreError> {
        let session = self.session.clone();
        self.cancellable(cancel, async move {
            Ok(session.schemas().await?.iter().map(SchemaEntry::from).collect())
        })
        .await
    }

    pub async fn objects(
        &self,
        scope: ObjectScopeArg,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<ObjectEntry>, CoreError> {
        let session = self.session.clone();
        self.cancellable(cancel, async move {
            Ok(session
                .objects(scope.into())
                .await?
                .iter()
                .map(ObjectEntry::from)
                .collect())
        })
        .await
    }

    // For a change the catalog did not see, such as a table the editor created.
    pub async fn refresh_objects(
        &self,
        scope: ObjectScopeArg,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<ObjectEntry>, CoreError> {
        let session = self.session.clone();
        self.cancellable(cancel, async move {
            Ok(session
                .refresh_objects(scope.into())
                .await?
                .iter()
                .map(ObjectEntry::from)
                .collect())
        })
        .await
    }

    pub async fn columns(
        &self,
        table: TableName,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<ColumnEntry>, CoreError> {
        let session = self.session.clone();
        self.cancellable(cancel, async move {
            Ok(session
                .columns(table.into())
                .await?
                .iter()
                .map(ColumnEntry::from)
                .collect())
        })
        .await
    }

    // What the filter bar offers on this table, read from the catalog's columns and the engine's dialect.
    pub async fn filter_choices(
        &self,
        table: TableName,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<FilterChoices, CoreError> {
        let session = self.session.clone();
        self.cancellable(cancel, async move {
            let columns = session.columns(table.into()).await?;
            let dialect = session.current_dialect().ok_or_else(not_connected)?;
            Ok(filter::choices(&*dialect, &columns))
        })
        .await
    }

    // Returns once the page is built and its read started, so a bad filter fails the call; rows come as run events.
    // `resume` is a server-paged table's next page, from the page before; `offset` is read through otherwise.
    #[expect(
        clippy::too_many_arguments,
        reason = "the page's table, sort, filter and window, the app's listener and its cancel, as the app passes them"
    )]
    pub async fn read_table_page(
        &self,
        table: TableName,
        sort: Option<ColumnSort>,
        filter: Option<TableFilterArg>,
        limit: u64,
        offset: u64,
        resume: Option<Arc<PageResume>>,
        listener: Box<dyn RunListener>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<TablePageRead>, CoreError> {
        let session = self.session.clone();
        let tasks = self.tasks.clone();
        let cancel = token(cancel);
        let position = match (resume, offset) {
            (Some(resume), _) => resume.position.clone(),
            (None, 0) => PagePosition::First,
            (None, rows) => PagePosition::Offset(rows),
        };
        on_runtime(&self.tasks, async move {
            let dialect = session.current_dialect().ok_or_else(not_connected)?;
            let filter = filter::filter_set(filter, &*dialect)?;
            let plan = plan_page(&session, table, sort_keys(sort), filter, limit, position, &cancel).await?;
            Ok(Arc::new(start_page(session, &tasks, plan, listener)))
        })
        .await
    }

    // Every row the filter selects, counted by the server, for the pager's last page.
    pub async fn table_row_count(
        &self,
        table: TableName,
        filter: Option<TableFilterArg>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<u64, CoreError> {
        let session = self.session.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let table: TableRef = table.into();
            let dialect = session.current_dialect().ok_or_else(not_connected)?;
            let filter = filter::filter_set(filter, &*dialect)?;
            let columns = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(CoreError::Cancelled),
                columns = session.columns(table.clone()) => columns?,
            };
            Ok(session
                .run_cancellable(OperationKind::Count, &cancel, |lease, options| {
                    let table = table.clone();
                    let columns = columns.clone();
                    let filter = filter.clone();
                    async move {
                        // Built before the count runs, so a filter the engine cannot take never reaches it.
                        let statement =
                            build_count(&*lease.dialect(), &table, &columns, &filter).map_err(OperationError::from)?;
                        Ok(lease.count_rows(&statement, options).await?)
                    }
                })
                .await?)
        })
        .await
    }

    // Of the whole table, so it says nothing exact about a filtered view; the app decides from it whether to count.
    pub async fn table_row_estimate(
        &self,
        table: TableName,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<RowEstimate, CoreError> {
        let session = self.session.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let table: TableRef = table.into();
            let estimate = session
                .run_cancellable(OperationKind::Metadata, &cancel, |lease, options| {
                    let table = table.clone();
                    async move { Ok(lease.table_estimate(&table, options).await?) }
                })
                .await?;
            Ok(RowEstimate::from(estimate.rows))
        })
        .await
    }

    // The row estimate and the engine's figures for the table, read in one metadata operation.
    pub async fn table_info(
        &self,
        table: TableName,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<TableInfoRecord, CoreError> {
        let session = self.session.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let table: TableRef = table.into();
            let (estimate, info) = session
                .run_cancellable(OperationKind::Metadata, &cancel, |lease, options| {
                    let table = table.clone();
                    async move {
                        // An estimate the engine refuses, as MongoDB's count on a view, is unknown; a lost link or
                        // a cancel still ends the read at table_info, which runs after it on the same lease.
                        let estimate = lease
                            .table_estimate(&table, options.clone())
                            .await
                            .map_or(RowCountEstimate::Unknown, |estimate| estimate.rows);
                        let info = lease.table_info(&table, options).await?;
                        Ok((estimate, info))
                    }
                })
                .await?;
            Ok(TableInfoRecord::new(estimate, info))
        })
        .await
    }

    // The table as the server defines it now. `kind` decides whether a CREATE script belongs: a view gets none.
    pub async fn table_structure(
        &self,
        table: TableName,
        kind: ObjectKindTag,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<TableStructure, CoreError> {
        let session = self.session.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let table: TableRef = table.into();
            // The catalog's kind wins over the app's, which a session saved before it was kept does not carry.
            let listed = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(CoreError::Cancelled),
                listed = catalog_kind(&session, &table) => listed,
            };
            let kind = listed.unwrap_or(kind);
            // The script is written in the dialect of the connection that read the definition.
            let (definition, dialect) = session
                .run_cancellable(OperationKind::Metadata, &cancel, |lease, options| {
                    let table = table.clone();
                    async move {
                        let definition = lease.fetch_table_definition(&table, options).await?;
                        Ok((definition, lease.dialect()))
                    }
                })
                .await?;
            Ok(structure::table_structure(&definition, &*dialect, kind))
        })
        .await
    }

    // None when the object is gone or the login cannot read its text, which servers do not tell apart.
    pub async fn object_definition(
        &self,
        object: ObjectEntry,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Option<ObjectSource>, CoreError> {
        let object = ObjectInfo::try_from(object)?;
        let session = self.session.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let definition = session
                .run_cancellable(OperationKind::Metadata, &cancel, |lease, options| {
                    let object = object.clone();
                    async move { Ok(lease.fetch_object_definition(&object, options).await?) }
                })
                .await?;
            Ok(definition.map(ObjectSource::from))
        })
        .await
    }

    pub fn health(&self) -> SessionHealthTag {
        health_tag(&self.session, &self.session.health().borrow())
    }

    // Waits until the health is no longer seen and returns it. Fails once the session is closed.
    pub async fn health_change(
        &self,
        seen: SessionHealthTag,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<SessionHealthTag, CoreError> {
        let session = self.session.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let mut health = session.health();
            loop {
                let now = health_tag(&session, &health.borrow_and_update());
                if !now.same_state(&seen) {
                    return Ok(now);
                }
                tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Err(CoreError::Cancelled),
                    changed = health.changed() => {
                        if changed.is_err() {
                            return Err(CoreError::failed("ffi.session_closed", "the session was closed"));
                        }
                    }
                }
            }
        })
        .await
    }

    // Connects again now, which is also the only way out of a failed health. An open transaction is lost.
    pub fn reconnect(&self) {
        self.session.signal(MonitorSignal::RetryNow);
    }

    // For an app that comes back or changes networks: a connection that answers is left alone with its open
    // transaction, and one that is gone is dialled again. What it finds comes through `health_change`. A server that
    // suspends when idle is not woken for it: its next statement finds a lost connection.
    pub fn check_connection(&self) {
        self.session.check_connection();
    }

    // Whether the device has a network. Without one a lost session waits instead of dialling, and dials at once when
    // it is back; one still up stays up. A server on this device is never offline.
    pub fn reachability(&self, reachable: bool) {
        self.session.report_reachability(if reachable {
            Reachability::Reachable
        } else {
            Reachability::Unreachable
        });
    }

    // None when the statement cannot run again or the engine can order by neither name nor position.
    pub fn sorted_query(
        &self,
        sql: String,
        columns: Vec<String>,
        column: u32,
        ascending: bool,
    ) -> Result<Option<String>, CoreError> {
        let dialect = self.session.current_dialect().ok_or_else(not_connected)?;
        let grammar = dialect.grammar();
        let Some(column) = usize::try_from(column).ok() else {
            return Ok(None);
        };
        let target = match sort_reference(&sql, grammar, &columns, column) {
            Some(SortReference::Name) => dialect.quote_identifier(&columns[column]),
            Some(SortReference::Position(position)) => position.to_string(),
            None => return Ok(None),
        };
        let direction = if ascending { "ASC" } else { "DESC" };
        Ok(with_order_by(&sql, grammar, &format!("{target} {direction}")))
    }

    // At the session's level now, read by the engine's own rules also while the session's link is down.
    pub fn gate_run(&self, sql: String) -> RunGate {
        safe_mode_gate::gate(&sql, self.session.grammar(), self.session.safe_mode())
    }

    // Whether running `sql` can change what the catalog lists. A COMMIT counts, since it may publish DDL run before it.
    pub fn changes_catalog(&self, sql: String) -> bool {
        tablepro_core::sql_syntax::changes_catalog(&sql, self.session.grammar())
    }

    /// The plans the connected server gives, in menu order. Empty for an
    /// engine without query-plan support.
    pub fn explain_variants(&self) -> Vec<ExplainVariantInfo> {
        self.session
            .explain_variants()
            .iter()
            .map(ExplainVariantInfo::from)
            .collect()
    }

    // What Safe Mode does to the plan `QueryEditor::explain` makes of `statement` with the engine's variant `variant_id`.
    pub fn gate_explain(&self, statement: String, variant_id: String) -> RunGate {
        let variant = crate::editor::variant_of(self.session.explain_variants(), &variant_id);
        let grammar = self.session.grammar();
        let statement = crate::editor::explained_text(&statement, variant, grammar);
        safe_mode_gate::gate_explain(statement, variant, grammar, self.session.safe_mode())
    }

    // The batches Run All sends with `QueryEditor::run_script`, each judged by Safe Mode at the session's level now.
    pub fn plan_script(&self, sql: String) -> ScriptPlanInfo {
        script::plan(&sql, self.session.grammar(), self.session.safe_mode())
    }

    // `caret` and the span count UTF-16 units. Split by the grammar `gate_run` and the driver read the text with.
    pub fn statement_at(&self, sql: String, caret: u32) -> Option<StatementSpan> {
        statement_at::statement_at(&sql, caret, self.session.grammar())
    }

    // `rows` of `result` under `columns` as INSERT statements for the connected engine, into `schema`.`table`.
    pub fn copy_result_as_insert(
        &self,
        result: Arc<ResultSet>,
        rows: Vec<u64>,
        columns: Vec<u32>,
        schema: Option<String>,
        table: String,
    ) -> Result<GridCopy, CoreError> {
        let dialect = self.session.current_dialect().ok_or_else(not_connected)?;
        copy_as_insert(&result, &rows, &columns, dialect, schema, &table)
    }

    // Whether the engine reads SQL, so an IN list is something it runs.
    pub fn speaks_sql(&self) -> bool {
        self.session.grammar().is_sql()
    }

    // What an editor splits and formats with, the one Safe Mode and the driver read by. A reconnect may change it, since
    // the server decides it on some engines.
    pub fn grammar(&self) -> SqlGrammarTag {
        self.session.grammar().into()
    }

    // One column's values of `rows` as an IN list in the connected engine's spelling.
    pub fn copy_result_in_clause(
        &self,
        result: Arc<ResultSet>,
        rows: Vec<u64>,
        column: u32,
    ) -> Result<GridCopy, CoreError> {
        let dialect = self.session.current_dialect().ok_or_else(not_connected)?;
        copy_in_clause(&result, &rows, column, dialect)
    }

    // Every value of `rows` under `columns` as one list of the connected engine's literals.
    pub fn copy_result_as_values(
        &self,
        result: Arc<ResultSet>,
        rows: Vec<u64>,
        columns: Vec<u32>,
    ) -> Result<GridCopy, CoreError> {
        let dialect = self.session.current_dialect().ok_or_else(not_connected)?;
        copy_as_values(&result, &rows, &columns, dialect)
    }

    // What completes at `caret`, in UTF-16 units of `text`, for an editor in `database` (None for the connection's).
    // None where nothing does, and where nothing is typed in a place that takes anything unless `asked`. The catalog
    // reads are the ones the object tree shares, so typing does not reach the server again. Where a statement can go
    // it offers the built-in snippets and the keywords of `saved_queries` this connection shows (core ADR 0129).
    pub async fn complete(
        &self,
        text: String,
        caret: u32,
        asked: bool,
        database: Option<String>,
        saved_queries: Option<Arc<SavedQueryStore>>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Option<Arc<CompletionList>>, CoreError> {
        let session = self.session.clone();
        let keywords = saved_queries.map(|store| store.queries.clone());
        self.cancellable(cancel, async move {
            let grammar = session.grammar();
            let Some(request) = CompletionRequest::new(&text, caret, grammar, asked) else {
                return Ok(None);
            };
            let snippets = if request.offers_snippets() {
                offered_snippets(&keyword_queries(keywords).await, Some(session.metadata().id), grammar)
            } else {
                Vec::new()
            };
            let Some(scope) = request.scope.clone() else {
                return Ok((!snippets.is_empty())
                    .then(|| Arc::new(request.list(&CatalogAnswer::default(), grammar, None, snippets))));
            };
            let dialect = session.current_dialect();
            let home = catalog_home(
                dialect.as_ref().map(|dialect| dialect.database_layout()),
                session.database(),
                database.as_deref(),
            );
            let answer = read_catalog(&session, scope, home).await;
            Ok(Some(Arc::new(request.list(
                &answer,
                grammar,
                dialect.as_deref(),
                snippets,
            ))))
        })
        .await
    }

    // The level every run goes through now, Read-only for a session that opened so.
    pub fn safe_mode(&self) -> SafeModeTag {
        self.session.safe_mode().into()
    }

    // A level saved while the session is open applies to it at once. False when `level` is on the other side of
    // Read-only, which takes a new connection; the session keeps its level until then.
    pub fn set_safe_mode(&self, level: SafeModeTag) -> bool {
        self.session.set_safe_mode(level.into())
    }

    // The table's rows as a save sees them, for a table tab that edits. `refresh` reads the catalog again, as a
    // tab's Refresh does, so the page that follows is read with the same columns.
    pub async fn table_editor(
        &self,
        table: TableName,
        refresh: bool,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<TableEditor>, CoreError> {
        TableEditor::open(self.session.clone(), self.tasks.clone(), table, refresh, cancel).await
    }

    // A query result's rows as a save sees them, when its statement reads one table and the driver traced its columns
    // (core ADR 0015); otherwise the editor carries the lock that says why not. `rows` is the run's only result set,
    // read outside a transaction in the session's own database, which the app checks.
    pub async fn result_editor(
        &self,
        sql: String,
        rows: Arc<ResultSet>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<TableEditor>, CoreError> {
        TableEditor::open_result(self.session.clone(), self.tasks.clone(), sql, rows, cancel).await
    }

    // `database` is where the editor runs: an engine that binds it at connect opens there, another moves there.
    pub async fn open_editor(
        &self,
        database: Option<String>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<QueryEditor>, CoreError> {
        let session = self.session.clone();
        let tasks = self.tasks.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let editor = editor_in(&session, database, &cancel).await?;
            let variants = session.explain_variants();
            Ok(Arc::new(QueryEditor::new(editor, tasks, variants, session.grammar())))
        })
        .await
    }

    // How the server's databases stand to the catalog; Single while there is no dialect to ask.
    pub fn database_layout(&self) -> DatabaseLayoutTag {
        self.session
            .current_dialect()
            .map_or(DatabaseLayoutTag::Single, |dialect| dialect.database_layout().into())
    }

    // The current connection's server, read again by a reconnect; None once the session closed.
    pub fn server(&self) -> Option<ServerIdentity> {
        self.session.server_info().as_ref().map(ServerIdentity::from)
    }

    // What to tell the user about how the connection opened. Read it once the session is there, and again after a
    // reconnect.
    pub fn warnings(&self) -> Vec<ConnectionWarningTag> {
        self.session
            .warnings()
            .into_iter()
            .map(ConnectionWarningTag::from)
            .collect()
    }

    // The database the connection was asked to open, as the user named it. None for a file or a login that named none.
    pub fn database(&self) -> Option<String> {
        self.session
            .database()
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
    }

    // The server's databases the login sees: the one the connection is in marked default, the engine's own system.
    pub async fn databases(&self, cancel: Option<Arc<CancelToken>>) -> Result<Vec<SchemaEntry>, CoreError> {
        let session = self.session.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let databases = session
                .run_cancellable(OperationKind::Metadata, &cancel, |lease, options| async move {
                    Ok(lease.list_databases(options).await?)
                })
                .await?;
            Ok(databases.iter().map(SchemaEntry::from).collect())
        })
        .await
    }

    // A key-value engine's key, read a window at a time; nothing is read until `read_more`.
    pub fn open_key(&self, key: String) -> Arc<KeyReader> {
        Arc::new(KeyReader::new(self.session.clone(), self.tasks.clone(), key))
    }

    // Editors opened from it close on their own.
    pub async fn close(&self) -> Result<(), CoreError> {
        let closing = self.session.begin_shutdown();
        on_runtime(&self.tasks, async move {
            closing
                .await
                .map(|_| ())
                .map_err(|failure| CoreError::failed("ffi.close_failed", failure.to_string()))
        })
        .await
    }
}

impl DatabaseSession {
    pub(crate) fn session(&self) -> &Arc<Session> {
        &self.session
    }

    pub(crate) fn tasks(&self) -> &Tasks {
        &self.tasks
    }

    // A catalog read is shared, so a cancel abandons this caller's wait and leaves the read to finish for the others.
    async fn cancellable<T, F>(&self, cancel: Option<Arc<CancelToken>>, work: F) -> Result<T, CoreError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, CoreError>> + Send + 'static,
    {
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            tokio::select! {
                biased;
                () = cancel.cancelled() => Err(CoreError::Cancelled),
                done = work => done,
            }
        })
        .await
    }
}

// A store that cannot be read offers the built-ins alone.
async fn keyword_queries(store: Option<SavedQueries>) -> Vec<SavedQuery> {
    let Some(store) = store else {
        return Vec::new();
    };
    match store.with_keywords().await {
        Ok(queries) => queries,
        Err(error) => {
            tracing::warn!(
                code = error.code(),
                "the saved query keywords were not read for completion"
            );
            Vec::new()
        }
    }
}

fn health_tag(session: &Session, health: &SessionHealth) -> SessionHealthTag {
    match health {
        SessionHealth::Online => SessionHealthTag::Online,
        SessionHealth::Reconnecting { attempt } => SessionHealthTag::Reconnecting { attempt: *attempt },
        SessionHealth::Offline => SessionHealthTag::Offline,
        SessionHealth::Failed { cause } => SessionHealthTag::Failed {
            cause: match cause {
                FailureCause::Authentication => FailureCauseTag::Authentication,
                FailureCause::Tls => FailureCauseTag::Tls,
                FailureCause::Configuration => FailureCauseTag::Configuration,
                FailureCause::HostKeyUnknown | FailureCause::HostKeyChanged | FailureCause::HostKeyRevoked => {
                    FailureCauseTag::HostKey
                }
            },
            reason: session
                .last_rejection()
                .and_then(|rejection| match CoreError::from((*rejection).clone()) {
                    CoreError::Failed { info } => Some(info),
                    CoreError::Cancelled => None,
                }),
        },
    }
}

// The kind the catalog lists the table under, where the catalog has been read and holds it.
async fn catalog_kind(session: &Session, table: &TableRef) -> Option<ObjectKindTag> {
    let scope = match &table.schema {
        Some(schema) => ObjectScope::Schema(schema.clone()),
        None => ObjectScope::DefaultSchema,
    };
    let objects = session.objects(scope).await.ok()?;
    objects
        .iter()
        .find(|object| object.name == table.name && object.kind.is_browsable())
        .map(|object| ObjectKindTag::from(object.kind))
}

fn not_connected() -> CoreError {
    CoreError::failed("ffi.not_connected", "the session has no connection")
}

pub(crate) fn sort_keys(sort: Option<ColumnSort>) -> Vec<SortKey> {
    sort.map(|sort| SortKey {
        column: usize::try_from(sort.column).unwrap_or(usize::MAX),
        ascending: sort.ascending,
    })
    .into_iter()
    .collect()
}

// The read builds its SQL again from its own lease, so it is spelled for that server even after a reconnect.
struct PagePlan {
    table: TableRef,
    columns: Arc<[ColumnInfo]>,
    identity: RowIdentity,
    filter: FilterSet,
    sort: Vec<SortKey>,
    position: PagePosition,
    limit: u64,
    visible_columns: u32,
    can_seek: bool,
    view_sql: Option<String>,
}

async fn plan_page(
    session: &Session,
    table: TableName,
    sort: Vec<SortKey>,
    filter: FilterSet,
    limit: u64,
    position: PagePosition,
    cancel: &CancellationToken,
) -> Result<PagePlan, CoreError> {
    let table: TableRef = table.into();
    let columns = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(CoreError::Cancelled),
        columns = session.columns(table.clone()) => columns?,
    };
    let identity = session
        .run_cancellable(OperationKind::Metadata, cancel, |lease, options| {
            let table = table.clone();
            async move { Ok(lease.row_identity(&table, options).await?) }
        })
        .await?;
    let dialect = session.current_dialect().ok_or_else(not_connected)?;
    let can_seek = paging_mode(dialect.table_paging(), &identity, &sort) != PagingMode::ServerPaging;
    // Built once here, so a filter the engine cannot take fails the call and never reaches the server.
    let spec = build_page(
        &*dialect,
        &PageRequest {
            table: &table,
            columns: &columns,
            filter: &filter,
            sort: &sort,
            identity: &identity,
            position: &position,
            limit,
        },
    )
    .map_err(OperationError::from)?;
    let view = ExportRequest {
        table: &table,
        columns: &columns,
        filter: &filter,
        sort: &sort,
        identity: &identity,
        fields: ExportFields::Listed,
    };
    let view_sql = build_view_sql(&*dialect, &view)
        .inspect_err(|error| tracing::debug!(%error, "the table view has no SQL of its own"))
        .ok();
    Ok(PagePlan {
        visible_columns: u32::try_from(spec.visible_columns()).unwrap_or(u32::MAX),
        can_seek,
        view_sql,
        table,
        columns,
        identity,
        filter,
        sort,
        position,
        limit,
    })
}

fn start_page(session: Arc<Session>, tasks: &Tasks, plan: PagePlan, listener: Box<dyn RunListener>) -> TablePageRead {
    let state = Arc::new(RunState::new(listener));
    let visible_columns = plan.visible_columns;
    let can_seek = plan.can_seek;
    let view_sql = plan.view_sql.clone();
    let next = Arc::new(Mutex::new(None));
    let landed = next.clone();
    let run = state.clone();
    drop(tasks.spawn_task(async move {
        let started = Instant::now();
        let outcome = match catch_panic(read_into(&session, &plan, &run, &landed)).await {
            Ok(Ok(())) => RunOutcome::Completed {
                elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            },
            Ok(Err(error)) => RunOutcome::from(CoreError::from(error)),
            Err(panic) => RunOutcome::from(CoreError::failed(
                "ffi.panicked",
                format!("the page read panicked: {panic}"),
            )),
        };
        // A pooled connection reads the page, so no transaction of the user's is left open.
        run.finish(outcome, TransactionStateTag::Idle);
    }));
    TablePageRead {
        run: Arc::new(QueryRun::new(state, tasks.clone())),
        visible_columns,
        can_seek,
        view_sql,
        next,
    }
}

// The run's cancel reaches the driver through the operation, so a cancel stops the statement on the server. The page
// streams through the run's byte limit into its store (ADR 0096).
async fn read_into(
    session: &Session,
    plan: &PagePlan,
    state: &Arc<RunState>,
    next: &Mutex<Option<PagePosition>>,
) -> Result<(), OperationError> {
    let limit = ByteLimit::EDITOR_DEFAULT;
    let store: Box<dyn ResultSink> = Box::new(RunSink::new(state.clone(), limit));
    // A page the server pages resumes past its whole page, so a cut would lose the rows between the cut and there.
    let sink: Box<dyn ResultSink> = match plan.can_seek {
        true => Box::new(ByteLimitSink::new(store, limit)),
        false => store,
    };
    let slot = Arc::new(tokio::sync::Mutex::new(PageSlot { sink, sent: false }));
    let read = session
        .run_cancellable(OperationKind::Page, &state.cancel, move |lease, options| {
            let slot = slot.clone();
            async move {
                if slot.lock().await.sent {
                    return Err(DriverError::ConnectionLost {
                        during: LossPhase::Statement,
                    }
                    .into());
                }
                let request = PageRequest {
                    table: &plan.table,
                    columns: &plan.columns,
                    filter: &plan.filter,
                    sort: &plan.sort,
                    identity: &plan.identity,
                    position: &plan.position,
                    limit: plan.limit,
                };
                stream_page::<OperationError>(&*lease, &request, &options, Box::new(SlotSink(slot))).await
            }
        })
        .await?;
    if let Some(position @ PagePosition::Resume(_)) = read.next {
        *next.lock().unwrap_or_else(PoisonError::into_inner) = Some(position);
    }
    Ok(())
}

// A read replayed on a new connection would put its rows in the store a second time, so a replay runs only while none
// has reached it.
struct PageSlot {
    sink: Box<dyn ResultSink>,
    sent: bool,
}

struct SlotSink(Arc<tokio::sync::Mutex<PageSlot>>);

#[async_trait::async_trait]
impl ResultSink for SlotSink {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        let mut slot = self.0.lock().await;
        slot.sent = true;
        slot.sink.accept(event).await
    }
}

impl std::fmt::Debug for DatabaseSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DatabaseSession")
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

// An editor session in `database`: an engine that binds it at connect opens there, another moves there. Run
// elsewhere, its statements would make their objects in the wrong database, so a failed move closes it.
pub(crate) async fn editor_in(
    session: &Session,
    database: Option<String>,
    cancel: &CancellationToken,
) -> Result<Arc<dyn EditorSession>, CoreError> {
    let database = database.filter(|name| !name.is_empty());
    let options = EditorSessionOptions {
        database: database.clone(),
        ..EditorSessionOptions::default()
    };
    let editor = session.open_editor_session(options, cancel).await?;
    if let Some(database) = database
        && editor.database().as_deref() != Some(database.as_str())
        && let Err(error) = editor
            .use_database(&database, CallOptions::new(None, cancel.clone()))
            .await
    {
        editor.close().await;
        return Err(error.into());
    }
    Ok(editor)
}

#[cfg(test)]
mod tests {
    use tablepro_core::meta::SchemaInfo;
    use tablepro_core::{DriverError, EditorSession, UnsupportedFeature};
    use tablepro_test_support::{ConnectionScript, FakeEditorSession, FakeReply, Replies};

    use super::*;
    use crate::test_session::started;

    fn database(name: &str, is_default: bool, is_system: bool) -> SchemaInfo {
        SchemaInfo {
            name: name.to_owned(),
            is_default,
            is_system,
        }
    }

    fn with_editor(editor: &Arc<FakeEditorSession>) -> ConnectionScript {
        let mut script = ConnectionScript::default();
        let opened: Arc<dyn EditorSession> = editor.clone();
        script.open_editor_session.always(FakeReply::ok(opened));
        script
    }

    #[tokio::test]
    async fn the_server_s_databases_come_with_the_one_in_use_and_the_engine_s_own_marked() {
        let mut script = ConnectionScript::default();
        script.list_databases.always(FakeReply::ok(vec![
            database("shop", true, false),
            database("analytics", false, false),
            database("mysql", false, true),
        ]));
        let (session, tasks) = started(script);
        let session = DatabaseSession::new(session, tasks);

        let databases = session.databases(None).await.unwrap();

        let listed: Vec<_> = databases
            .iter()
            .map(|entry| (entry.name.as_str(), entry.is_default, entry.is_system))
            .collect();
        assert_eq!(
            listed,
            [
                ("shop", true, false),
                ("analytics", false, false),
                ("mysql", false, true)
            ]
        );
    }

    #[tokio::test]
    async fn an_editor_opened_for_another_database_moves_there() {
        let editor = Arc::new(FakeEditorSession::new(Replies::default()));
        editor.set_database(Some("shop"));
        let (session, tasks) = started(with_editor(&editor));
        let session = DatabaseSession::new(session, tasks);

        let opened = session.open_editor(Some("analytics".to_owned()), None).await.unwrap();

        assert_eq!(editor.moves(), ["analytics"]);
        assert_eq!(opened.database().as_deref(), Some("analytics"));
    }

    #[tokio::test]
    async fn an_editor_the_engine_opened_in_its_database_is_not_moved_again() {
        let editor = Arc::new(FakeEditorSession::new(Replies::default()));
        editor.set_database(Some("analytics"));
        editor.refuse_moves(DriverError::Unsupported {
            feature: UnsupportedFeature::DatabaseSwitching,
        });
        let (session, tasks) = started(with_editor(&editor));
        let session = DatabaseSession::new(session, tasks);

        let opened = session.open_editor(Some("analytics".to_owned()), None).await.unwrap();

        assert!(editor.moves().is_empty());
        assert_eq!(opened.database().as_deref(), Some("analytics"));
    }

    #[tokio::test]
    async fn an_editor_that_cannot_reach_its_database_is_closed_and_the_open_fails() {
        let editor = Arc::new(FakeEditorSession::new(Replies::default()));
        editor.refuse_moves(DriverError::Unsupported {
            feature: UnsupportedFeature::DatabaseSwitching,
        });
        let (session, tasks) = started(with_editor(&editor));
        let session = DatabaseSession::new(session, tasks);

        let refused = session
            .open_editor(Some("analytics".to_owned()), None)
            .await
            .unwrap_err();

        assert_eq!(refused.code(), "unsupported.database_switching");
        assert!(editor.is_closed(), "the editor was left open in the wrong database");
    }

    #[tokio::test]
    async fn a_server_with_databases_says_how_they_stand_to_its_schemas() {
        let (session, tasks) = started(ConnectionScript::default());
        let session = DatabaseSession::new(session, tasks);

        // The fake dialect, as a file, reaches one database.
        assert_eq!(session.database_layout(), DatabaseLayoutTag::Single);
        assert_eq!(session.database(), None);
    }

    fn identity(server: ServerInfo) -> Option<ServerIdentity> {
        let (session, tasks) = started(ConnectionScript {
            server_info: server,
            ..ConnectionScript::default()
        });
        DatabaseSession::new(session, tasks).server()
    }

    #[tokio::test]
    async fn a_server_shows_its_release_and_keeps_the_report_that_says_more() {
        let server = ServerInfo::new("PostgreSQL", "16.4 (Debian 16.4-1.pgdg120+1)", 16, 4, 0).with_release("16.4");

        assert_eq!(
            identity(server),
            Some(ServerIdentity {
                product: "PostgreSQL".to_owned(),
                version: Some("16.4".to_owned()),
                report: Some("16.4 (Debian 16.4-1.pgdg120+1)".to_owned()),
                kind: ServerKind::Server,
            })
        );
    }

    #[tokio::test]
    async fn a_library_in_this_process_is_no_server() {
        let server = ServerInfo::library("SQLite", "3.53.4", 3, 53, 4);

        assert_eq!(
            identity(server),
            Some(ServerIdentity {
                product: "SQLite".to_owned(),
                version: Some("3.53.4".to_owned()),
                report: None,
                kind: ServerKind::Library,
            })
        );
    }

    #[tokio::test]
    async fn a_server_that_did_not_say_its_version_shows_the_product_alone() {
        let server = ServerInfo::new("MongoDB", "", 0, 0, 0);

        let shown = identity(server).unwrap();

        assert_eq!(
            (shown.product.as_str(), shown.version, shown.report),
            ("MongoDB", None, None)
        );
    }

    #[tokio::test]
    async fn a_closed_session_has_no_server() {
        let (session, tasks) = started(ConnectionScript::default());
        let session = DatabaseSession::new(session, tasks);

        session.close().await.unwrap();

        assert_eq!(session.server(), None);
    }
}
