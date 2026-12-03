mod protocol;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use async_trait::async_trait;
use secrecy::ExposeSecret;
use tablepro_core::column::{ColumnInfo, ColumnType, SqlExpression};
use tablepro_core::ddl::{InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::{
    BindError, BindTarget, DialectCapabilities, InsertConflict, KeysetDirection, LiteralError, Placeholder, SqlDialect,
};
use tablepro_core::meta::{
    EngineRowId, EngineRowIdPart, IndexInfo, ObjectInfo, ObjectKind, ObjectScope, RowCountEstimate, RowIdentity,
    SchemaInfo, TableEstimate, TableRef,
};
use tablepro_core::sql_syntax::{
    ExpressionSyntaxError, HistoryRecording, MAX_EXPRESSION_LEN, MAX_TYPE_LEN, SqlGrammar, TypeSyntaxError,
    parse_expression, parse_type,
};
use tablepro_core::statement::Statement;
use tablepro_core::value::Value;
use tablepro_core::{
    AuthMode, CallOptions, CommitResolution, CommitResolutionSupport, CommitToken, ConfigError, ConnectOptions,
    ConnectTarget, Connection, Credentials, DataModel, DatabaseDriver, DriverCapabilities, DriverError, EditorSession,
    EditorSessionId, EditorSessionOptions, EditorSessionState, EditorSessionStatus, EndpointKind, EstimateQuality,
    ForeignKeyInfo, LinkState, LinkWatch, LossPhase, QueryResult, ReadOnlyEnforcement, ReadStatement, ResultEvent,
    ResultSink, RowLimit, RunEnd, RunOptions, RunSummary, ScriptExecution, ServerInfo, ServerNameOverride, SinkFlow,
    StatementStop, StreamSummary, TlsCapabilities, TlsMode, TransactionState, TransportRoute, UnsupportedFeature,
    UserSql, WriteAtomicity, WriteBatch, WriteReport,
};
use tokio::sync::Mutex;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use protocol::{ConnectConfig, HanaClient, HanaEnvelope, cell};

const TLS_MODES: &[TlsMode] = &[TlsMode::Disable, TlsMode::Prefer, TlsMode::Require, TlsMode::VerifyFull];
const OBJECT_KINDS: &[ObjectKind] = &[
    ObjectKind::Table,
    ObjectKind::View,
    ObjectKind::Procedure,
    ObjectKind::Function,
    ObjectKind::Trigger,
];

static TLS_CAPABILITIES: TlsCapabilities = TlsCapabilities {
    modes: TLS_MODES,
    default_mode: TlsMode::VerifyFull,
    tls_ports: &[443],
    ca_file: true,
    client_identity: true,
    server_name_override: ServerNameOverride::AnyRoute,
};

static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: DataModel::Relational,
    endpoint: EndpointKind::Network { default_port: 30015 },
    auth_modes: &[AuthMode::Password],
    username_required: true,
    tls: Some(TLS_CAPABILITIES),
    read_only: ReadOnlyEnforcement::ClientGuard,
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    row_count_estimate: EstimateQuality::Unavailable,
    object_kinds: OBJECT_KINDS,
    database_required: false,
    network_options: &[],
    statement_stop: StatementStop::Server,
};

#[derive(Debug, Default, Clone, Copy)]
pub struct HanaDriver;

#[async_trait]
impl DatabaseDriver for HanaDriver {
    fn id(&self) -> &'static str {
        "hana"
    }
    fn display_name(&self) -> &'static str {
        "SAP HANA"
    }
    fn capabilities(&self) -> &'static DriverCapabilities {
        &CAPABILITIES
    }

    async fn connect(
        &self,
        options: ConnectOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn Connection>, DriverError> {
        let ConnectTarget::Network(target) = options.target else {
            return Err(DriverError::Unsupported {
                feature: UnsupportedFeature::DatabaseFile,
            });
        };
        target
            .tls
            .validate(&TLS_CAPABILITIES, target.transport.kind().class())?;
        let TransportRoute::Tcp(endpoint) = target.transport.route() else {
            return Err(DriverError::Config(ConfigError::NetworkOptionUnsupported));
        };
        let Credentials::Password {
            ref username,
            ref password,
        } = target.credentials
        else {
            return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
        };
        let identity = target.tls.client_identity.as_ref();
        let config = ConnectConfig {
            host: endpoint.host().to_owned(),
            port: endpoint.port(),
            username: username.clone(),
            password: password.expose_secret().to_owned(),
            schema: target.database.clone().unwrap_or_default(),
            tls_mode: match target.tls.mode {
                TlsMode::Disable => "disabled",
                TlsMode::Prefer => "preferred",
                TlsMode::Require => "required",
                TlsMode::VerifyCa => "verifyCa",
                TlsMode::VerifyFull | TlsMode::Strict => "verifyIdentity",
            }
            .to_owned(),
            tls_server_name: target.tls_server_name().to_owned(),
            ca_certificate_path: target
                .tls
                .ca_file
                .as_ref()
                .map_or_else(String::new, |p| p.to_string_lossy().into_owned()),
            client_certificate_path: identity
                .map_or_else(String::new, |i| i.certificate.to_string_lossy().into_owned()),
            client_key_path: identity.map_or_else(String::new, |i| i.key.to_string_lossy().into_owned()),
            connect_timeout_seconds: options.liveness.login_timeout.as_secs_f64(),
        };
        let client = tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            result = HanaClient::connect(config.clone()) => result?,
        };
        let server = version_info(&client.server_version);
        Ok(Arc::new(HanaConnection {
            client: Arc::new(Mutex::new(client)),
            config,
            server,
            dialect: Arc::new(HanaDialect),
            link: LinkWatch::new(),
            read_only: options.workspace_settings.read_only,
            closed: AtomicBool::new(false),
        }))
    }
}

struct HanaConnection {
    client: Arc<Mutex<HanaClient>>,
    config: ConnectConfig,
    server: ServerInfo,
    dialect: Arc<HanaDialect>,
    link: LinkWatch,
    read_only: bool,
    closed: AtomicBool,
}

impl HanaConnection {
    async fn execute(&self, sql: &str, cap: u64, options: &CallOptions) -> Result<HanaEnvelope, DriverError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(DriverError::ConnectionLost {
                during: tablepro_core::LossPhase::Idle,
            });
        }
        let timeout = options.deadline().map_or(30, |deadline| {
            deadline
                .saturating_duration_since(tokio::time::Instant::now())
                .as_secs()
                .max(1)
        });
        self.client
            .lock()
            .await
            .execute(sql, cap, timeout, options.cancel())
            .await
    }
}

#[async_trait]
impl Connection for HanaConnection {
    fn server_info(&self) -> &ServerInfo {
        &self.server
    }
    fn dialect(&self) -> Arc<dyn SqlDialect> {
        self.dialect.clone()
    }
    fn read_only(&self) -> bool {
        self.read_only
    }
    fn link_state(&self) -> LinkState {
        self.link.state()
    }
    fn lost(&self) -> WaitForCancellationFutureOwned {
        self.link.lost()
    }

    async fn probe(&self, options: CallOptions) -> Result<(), DriverError> {
        self.client.lock().await.ping(options.cancel()).await
    }

    async fn list_schemas(&self, options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        let result = self
            .execute(
                "SELECT SCHEMA_NAME FROM SYS.SCHEMAS ORDER BY SCHEMA_NAME",
                100_000,
                &options,
            )
            .await?;
        let current_schema = self.client.lock().await.current_schema.clone();
        Ok(result
            .rows
            .into_iter()
            .map(|row| row.into_iter().map(cell).collect::<Vec<_>>())
            .filter_map(|row| text_at(&row, 0))
            .map(|name| SchemaInfo {
                is_default: name == current_schema,
                is_system: name == "SYS" || name.starts_with("_") || name.starts_with("SAP_"),
                name,
            })
            .collect())
    }

    async fn list_objects(&self, scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        let schema = match scope {
            ObjectScope::DefaultSchema => self.client.lock().await.current_schema.clone(),
            ObjectScope::Schema(schema) => schema.clone(),
            ObjectScope::AllSchemas => String::new(),
        };
        let filter = if schema.is_empty() {
            String::new()
        } else {
            format!(" WHERE SCHEMA_NAME = {}", quote_text(&schema))
        };
        let sql = format!("SELECT SCHEMA_NAME, OBJECT_NAME, OBJECT_TYPE FROM SYS.OBJECTS{filter} AND OBJECT_TYPE IN ('TABLE','VIEW','PROCEDURE','FUNCTION','TRIGGER') ORDER BY SCHEMA_NAME, OBJECT_NAME").replace("OBJECTS AND", "OBJECTS WHERE");
        let result = self.execute(&sql, 1_000_000, &options).await?;
        Ok(result
            .rows
            .into_iter()
            .map(|row| row.into_iter().map(cell).collect::<Vec<_>>())
            .filter_map(|row| {
                let schema = text_at(&row, 0)?;
                let name = text_at(&row, 1)?;
                let kind = match text_at(&row, 2)?.as_str() {
                    "TABLE" => ObjectKind::Table,
                    "VIEW" => ObjectKind::View,
                    "PROCEDURE" => ObjectKind::Procedure,
                    "FUNCTION" => ObjectKind::Function,
                    "TRIGGER" => ObjectKind::Trigger,
                    _ => return None,
                };
                Some(ObjectInfo::new(Some(schema), name, kind))
            })
            .collect())
    }

    async fn fetch_columns(&self, table: &TableRef, options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        let schema = table
            .schema
            .as_deref()
            .unwrap_or(&self.client.lock().await.current_schema)
            .to_owned();
        let sql = format!(
            "SELECT COLUMN_NAME, DATA_TYPE_NAME, IS_NULLABLE, IS_IDENTITY, GENERATION_TYPE, DEFAULT_VALUE FROM SYS.TABLE_COLUMNS WHERE SCHEMA_NAME = {} AND TABLE_NAME = {} ORDER BY POSITION",
            quote_text(&schema),
            quote_text(&table.name)
        );
        let result = self.execute(&sql, 100_000, &options).await?;
        Ok(result
            .rows
            .into_iter()
            .map(|row| row.into_iter().map(cell).collect::<Vec<_>>())
            .filter_map(|row| {
                Some(ColumnInfo {
                    name: text_at(&row, 0)?,
                    column_type: ColumnType::untyped_text(text_at(&row, 1)?),
                    nullable: text_at(&row, 2).as_deref() == Some("TRUE"),
                    primary_key: false,
                    is_auto_increment: text_at(&row, 3).as_deref() == Some("TRUE"),
                    is_generated: text_at(&row, 4).is_some_and(|v| !v.is_empty()),
                    partition_scoped: false,
                    default: tablepro_core::column::ColumnDefault::None,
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
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::Tables,
        })
    }
    async fn row_identity(&self, _table: &TableRef, _options: CallOptions) -> Result<RowIdentity, DriverError> {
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
        if !statement.params().is_empty() {
            return Err(DriverError::Protocol(
                "HANA generated parameters are not implemented".to_owned(),
            ));
        }
        Ok(self
            .execute(statement.sql(), limit.get(), &options)
            .await?
            .into_query_result())
    }

    async fn count_rows(&self, statement: &Statement, options: CallOptions) -> Result<u64, DriverError> {
        let result = self.execute(statement.sql(), 1, &options).await?;
        let row = result
            .rows
            .into_iter()
            .next()
            .unwrap_or_default()
            .into_iter()
            .map(cell)
            .collect::<Vec<_>>();
        text_at(&row, 0)
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| DriverError::Protocol("HANA count returned no integer".to_owned()))
    }

    async fn stream_read(
        &self,
        _read: &ReadStatement,
        _sink: Box<dyn ResultSink>,
        _options: CallOptions,
    ) -> Result<StreamSummary, DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::SqlDump,
        })
    }
    async fn write_batch(&self, _batch: &WriteBatch, _options: CallOptions) -> Result<WriteReport, DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::Tables,
        })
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
        _options: EditorSessionOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn EditorSession>, DriverError> {
        let client = HanaClient::connect(self.config.clone()).await?;
        if cancel.is_cancelled() {
            return Err(DriverError::Cancelled);
        }
        Ok(Arc::new(HanaEditorSession {
            id: EditorSessionId::new(),
            client: Arc::new(Mutex::new(client)),
            status: Arc::new(EditorSessionStatus::new()),
        }))
    }

    async fn close(&self) -> Result<(), DriverError> {
        self.closed.store(true, Ordering::SeqCst);
        self.client.lock().await.close().await;
        Ok(())
    }
}

struct HanaEditorSession {
    id: EditorSessionId,
    client: Arc<Mutex<HanaClient>>,
    status: Arc<EditorSessionStatus>,
}

#[async_trait]
impl EditorSession for HanaEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }
    fn state(&self) -> EditorSessionState {
        self.status.state()
    }
    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.status.begin()?;
        let guard = options.cancel.clone().drop_guard();
        let client = self.client.clone();
        let status = self.status.clone();
        let running = tokio::spawn(async move {
            let started = Instant::now();
            let mut sink = sink;
            let result = client
                .lock()
                .await
                .execute(
                    sql.as_str(),
                    options.row_limit.get(),
                    options.deadline.map_or(30, |d| d.as_secs().max(1)),
                    &options.cancel,
                )
                .await;
            let end = match result {
                Ok(envelope) if envelope.has_result_set => {
                    let query = envelope.into_query_result();
                    let retained = query.rows.len() as u64;
                    if sink
                        .accept(ResultEvent::ResultSetStarted {
                            columns: query.columns.clone(),
                        })
                        .await
                        == SinkFlow::Continue
                    {
                        let _ = sink.accept(ResultEvent::Rows(query.rows)).await;
                        let _ = sink
                            .accept(ResultEvent::ResultSetFinished {
                                retained,
                                total_rows: Some(retained),
                                truncation: tablepro_core::Truncation::Complete,
                            })
                            .await;
                    }
                    RunEnd::Completed
                }
                Ok(envelope) => {
                    let _ = sink
                        .accept(ResultEvent::CommandCompleted {
                            rows_affected: u64::try_from(envelope.rows_affected).ok(),
                        })
                        .await;
                    RunEnd::Completed
                }
                Err(DriverError::Cancelled) => RunEnd::Cancelled,
                Err(error) => RunEnd::Failed(error),
            };
            status.finish();
            Ok(RunSummary {
                elapsed: started.elapsed(),
                end,
                transaction_state: TransactionState::Idle,
            })
        });
        let outcome = running.await.unwrap_or_else(|_| {
            self.status.lose();
            Err(DriverError::ConnectionLost {
                during: LossPhase::Statement,
            })
        });
        drop(guard.disarm());
        outcome
    }
    async fn transaction_state(&self, _options: CallOptions) -> Result<TransactionState, DriverError> {
        Ok(TransactionState::Idle)
    }
    async fn close(&self) {
        self.client.lock().await.close().await;
        self.status.lose();
    }
}

#[derive(Debug)]
struct HanaDialect;

impl SqlDialect for HanaDialect {
    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            exact_row_counts: true,
            insert_conflict: InsertConflict::Refused,
        }
    }
    fn grammar(&self) -> SqlGrammar {
        SqlGrammar::MsSql
    }
    fn quote_identifier(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
    fn placeholder(&self, _ordinal: usize, value: Value, _target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        literal(&value)
            .map(Placeholder::inline)
            .map_err(|_| BindError::Unrepresentable {
                expected: "a SAP HANA value",
                found: value.variant_name(),
            })
    }
    fn literal(&self, value: &Value, _column: &ColumnType) -> Result<String, LiteralError> {
        literal(value)
    }
    fn escape_like_text(&self, text: &str) -> String {
        text.replace('!', "!!").replace('%', "!%").replace('_', "!_")
    }
    fn row_window(&self, order_by: Option<&str>, limit: u64, offset: u64) -> String {
        format!(
            "{} LIMIT {limit} OFFSET {offset}",
            order_by
                .filter(|s| !s.trim().is_empty())
                .map_or_else(String::new, |s| format!(" ORDER BY {s}"))
        )
    }
    fn row_value_after(&self, keys: &[String], markers: &[String], direction: KeysetDirection) -> String {
        format!(
            "({}) {} ({})",
            keys.join(", "),
            direction.comparison(),
            markers.join(", ")
        )
    }
    fn engine_row_id(&self, _id: EngineRowId) -> Option<String> {
        None
    }
    fn engine_row_id_column(&self, _part: EngineRowIdPart) -> Option<String> {
        None
    }
    fn parse_type(&self, text: &str) -> Result<ColumnType, TypeSyntaxError> {
        Ok(ColumnType::untyped_text(
            parse_type(SqlGrammar::MsSql, text, MAX_TYPE_LEN)?.text,
        ))
    }
    fn parse_expression(&self, text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        Ok(SqlExpression::from_catalog_text(
            parse_expression(SqlGrammar::MsSql, text, MAX_EXPRESSION_LEN)?.text,
        ))
    }
    fn history_recording(&self, sql: &str) -> HistoryRecording {
        SqlGrammar::MsSql.history_recording(sql)
    }
}

fn literal(value: &Value) -> Result<String, LiteralError> {
    match value {
        Value::Null => Ok("NULL".to_owned()),
        Value::Bool(v) => Ok(if *v { "TRUE" } else { "FALSE" }.to_owned()),
        Value::Int32(v) => Ok(v.to_string()),
        Value::Int(v) => Ok(v.to_string()),
        Value::UInt(v) => Ok(v.to_string()),
        Value::Float32(v) if v.is_finite() => Ok(v.to_string()),
        Value::Float64(v) if v.is_finite() => Ok(v.to_string()),
        Value::Text(v) => Ok(quote_text(v)),
        Value::Bytes(v) => Ok(format!("X'{}'", tablepro_core::hex::encode_lower(v))),
        other => tablepro_core::export::value_to_text(other)
            .map(|v| quote_text(&v))
            .ok_or(LiteralError::Unrepresentable {
                found: other.variant_name(),
            }),
    }
}

fn quote_text(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}
fn text_at(row: &[Value], index: usize) -> Option<String> {
    match row.get(index)? {
        Value::Text(v) => Some(v.clone()),
        Value::Null => None,
        other => tablepro_core::export::value_to_text(other),
    }
}

fn version_info(version: &str) -> ServerInfo {
    let mut numbers = version.split('.').filter_map(|p| p.parse::<u32>().ok());
    ServerInfo::new(
        "SAP HANA",
        version,
        numbers.next().unwrap_or(0),
        numbers.next().unwrap_or(0),
        numbers.next().unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_metadata_matches_hana() {
        assert_eq!(HanaDriver.id(), "hana");
        assert_eq!(HanaDriver.display_name(), "SAP HANA");
        assert_eq!(HanaDriver.capabilities().default_port(), Some(30015));
        assert!(HanaDriver.capabilities().object_kinds.contains(&ObjectKind::Procedure));
    }

    #[test]
    fn dialect_quotes_hana_identifiers_and_values() {
        let dialect = HanaDialect;

        assert_eq!(dialect.quote_identifier("a\"b"), "\"a\"\"b\"");
        assert_eq!(literal(&Value::Text("O'Brien".to_owned())).unwrap(), "'O''Brien'");
        assert_eq!(literal(&Value::Bytes(vec![0, 15, 255])).unwrap(), "X'000fff'");
        assert_eq!(dialect.escape_like_text("50%_!"), "50!%!_!!");
    }

    #[test]
    fn dialect_builds_hana_row_windows() {
        let dialect = HanaDialect;

        assert_eq!(dialect.row_window(None, 25, 50), " LIMIT 25 OFFSET 50");
        assert_eq!(
            dialect.row_window(Some("\"ID\" DESC"), 25, 50),
            " ORDER BY \"ID\" DESC LIMIT 25 OFFSET 50"
        );
    }
}
