use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_core::column::{ColumnDefault, ColumnInfo, ColumnType, SqlExpression};
use tablepro_core::ddl::{InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{
    IndexInfo, ObjectInfo, ObjectKind, ObjectScope, RowCountEstimate, RowIdentity, SchemaInfo, TableEstimate, TableRef,
    TableStorage,
};
use tablepro_core::statement::Statement;
use tablepro_core::value::Value;
use tablepro_core::{
    CallOptions, CommitResolution, CommitToken, Connection, DriverError, EditorSession, EditorSessionOptions,
    ForeignKeyInfo, LinkState, LinkWatch, LossPhase, ReadStatement, ResultSink, RowLimit, ServerInfo, StreamSummary,
    UnsupportedFeature, WriteBatch, WriteReport, send_query_result,
};
use tokio::sync::Mutex;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::dialect::{HanaDialect, quote_text};
use crate::editor::HanaEditorSession;
use crate::protocol::{ConnectConfig, HanaClient, HanaEnvelope, cell};

pub(crate) struct HanaConnection {
    client: Arc<Mutex<HanaClient>>,
    config: ConnectConfig,
    server: ServerInfo,
    dialect: Arc<HanaDialect>,
    link: LinkWatch,
    read_only: bool,
    closed: AtomicBool,
}

impl HanaConnection {
    pub(crate) fn new(client: HanaClient, config: ConnectConfig, server: ServerInfo, read_only: bool) -> Self {
        Self {
            client: Arc::new(Mutex::new(client)),
            config,
            server,
            dialect: Arc::new(HanaDialect),
            link: LinkWatch::new(),
            read_only,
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

    async fn execute(&self, sql: &str, cap: u64, options: &CallOptions) -> Result<HanaEnvelope, DriverError> {
        self.ensure_open()?;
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

    async fn schema_or_current(&self, schema: Option<&str>) -> String {
        match schema {
            Some(schema) => schema.to_owned(),
            None => self.client.lock().await.current_schema.clone(),
        }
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
        self.ensure_open()?;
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
                is_system: name == "SYS" || name.starts_with('_') || name.starts_with("SAP_"),
                name,
            })
            .collect())
    }

    async fn list_objects(&self, scope: &ObjectScope, options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        let schema = match scope {
            ObjectScope::DefaultSchema => Some(self.client.lock().await.current_schema.clone()),
            ObjectScope::Schema(schema) => Some(schema.clone()),
            ObjectScope::AllSchemas => None,
        };
        let result = self
            .execute(&objects_query(schema.as_deref()), 1_000_000, &options)
            .await?;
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
        let schema = self.schema_or_current(table.schema.as_deref()).await;
        let sql = format!(
            "SELECT COLUMN_NAME, DATA_TYPE_NAME, IS_NULLABLE, IS_IDENTITY, GENERATION_TYPE, DEFAULT_VALUE \
             FROM SYS.TABLE_COLUMNS WHERE SCHEMA_NAME = {} AND TABLE_NAME = {} ORDER BY POSITION",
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
                    default: column_default(text_at(&row, 5)),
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

    async fn table_storage(&self, table: &TableRef, options: CallOptions) -> Result<TableStorage, DriverError> {
        let schema = self.schema_or_current(table.schema.as_deref()).await;
        let result = self
            .execute(&table_type_query(&schema, &table.name), 1, &options)
            .await?;
        let table_type = result
            .rows
            .into_iter()
            .next()
            .map(|row| row.into_iter().map(cell).collect::<Vec<_>>())
            .and_then(|row| text_at(&row, 0));
        Ok(TableStorage {
            strict: false,
            row_store: table_type.is_some_and(|table_type| table_type.eq_ignore_ascii_case("ROW")),
        })
    }

    // The helper returns a page whole, so the read is held and then sent.
    async fn stream_bound(
        &self,
        statement: &Statement,
        limit: RowLimit,
        sink: &mut dyn ResultSink,
        options: CallOptions,
    ) -> Result<(), DriverError> {
        if !statement.params().is_empty() {
            return Err(DriverError::Protocol(
                "HANA generated parameters are not implemented".to_owned(),
            ));
        }
        let result = self
            .execute(statement.sql(), limit.get(), &options)
            .await?
            .into_query_result();
        send_query_result(result, sink).await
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
        Ok(Arc::new(HanaEditorSession::new(client, self.read_only)))
    }

    async fn close(&self) -> Result<(), DriverError> {
        self.closed.store(true, Ordering::SeqCst);
        self.client.lock().await.close().await;
        Ok(())
    }
}

fn objects_query(schema: Option<&str>) -> String {
    let schema_filter = schema.map_or_else(String::new, |schema| {
        format!("SCHEMA_NAME = {} AND ", quote_text(schema))
    });
    format!(
        "SELECT SCHEMA_NAME, OBJECT_NAME, OBJECT_TYPE FROM SYS.OBJECTS \
         WHERE {schema_filter}OBJECT_TYPE IN ('TABLE','VIEW','PROCEDURE','FUNCTION','TRIGGER') \
         ORDER BY SCHEMA_NAME, OBJECT_NAME"
    )
}

// A name from the editor's text has lost its quotes, and SAP HANA folds an unquoted one to upper case, so the name as
// written is tried first and its upper case second.
fn table_type_query(schema: &str, table: &str) -> String {
    let schema = quote_text(schema);
    let table = quote_text(table);
    format!(
        "SELECT TABLE_TYPE FROM SYS.TABLES \
         WHERE SCHEMA_NAME IN ({schema}, UPPER({schema})) AND TABLE_NAME IN ({table}, UPPER({table})) \
         ORDER BY CASE WHEN SCHEMA_NAME = {schema} THEN 0 ELSE 1 END, CASE WHEN TABLE_NAME = {table} THEN 0 ELSE 1 END \
         LIMIT 1"
    )
}

fn column_default(text: Option<String>) -> ColumnDefault {
    match text.map(|text| text.trim().to_owned()).filter(|text| !text.is_empty()) {
        Some(text) => ColumnDefault::Expression(SqlExpression::from_catalog_text(text)),
        None => ColumnDefault::None,
    }
}

fn text_at(row: &[Value], index: usize) -> Option<String> {
    match row.get(index)? {
        Value::Text(v) => Some(v.clone()),
        Value::Null => None,
        other => tablepro_core::export::value_to_text(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects_query_builds_the_where_clause_directly() {
        assert!(objects_query(None).contains("SYS.OBJECTS WHERE OBJECT_TYPE IN"));
        assert!(objects_query(Some("FOO")).contains("WHERE SCHEMA_NAME = 'FOO' AND OBJECT_TYPE IN"));
        // A schema literal that itself contains "OBJECTS AND" survives.
        let hazard = objects_query(Some("X OBJECTS AND Y"));
        assert!(
            hazard.contains("SCHEMA_NAME = 'X OBJECTS AND Y' AND OBJECT_TYPE IN"),
            "{hazard}"
        );
    }

    #[test]
    fn table_type_query_tries_the_name_as_written_then_folded() {
        let sql = table_type_query("APP", "places");
        assert!(sql.contains("TABLE_NAME IN ('places', UPPER('places'))"), "{sql}");
        assert!(sql.contains("SCHEMA_NAME IN ('APP', UPPER('APP'))"), "{sql}");
        assert!(table_type_query("APP", "it's").contains("'it''s'"));
    }

    #[test]
    fn column_default_treats_a_value_as_a_server_expression() {
        assert_eq!(column_default(None), ColumnDefault::None);
        assert_eq!(column_default(Some("  ".to_owned())), ColumnDefault::None);
        assert!(matches!(
            column_default(Some("42".to_owned())),
            ColumnDefault::Expression(_)
        ));
    }
}
