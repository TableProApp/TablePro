use tablepro_core::column::{ColumnInfo, ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DatabaseLayout, DialectCapabilities, InsertBatchLimits, InsertConflict, KeysetDirection,
    LiteralError, Placeholder, SqlDialect,
};
use tablepro_core::filter::FilterOp;
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::sql_syntax::{ExpressionSyntaxError, HistoryRecording, SqlGrammar, TypeSyntaxError, WithholdReason};
use tablepro_core::value::Value;

/// Weaviate has no SQL. A class's page, count, export and saves are the
/// REST and GraphQL calls the driver builds, not SQL, so the SQL
/// fragments below write nothing.
///
/// The grammar is `Mongo` for now: the app's document path keys off it,
/// and there is no `SqlGrammar::Weaviate` yet. A dedicated grammar and a
/// Weaviate arm in `tablepro_core::document` are the shared-core change
/// that lets the table tab build Weaviate reads instead of mongosh; see
/// `docs/drivers/weaviate.md`.
#[derive(Debug, Default, Clone, Copy)]
pub struct WeaviateDialect;

impl SqlDialect for WeaviateDialect {
    fn database_layout(&self) -> DatabaseLayout {
        DatabaseLayout::AsSchemas
    }

    /// An object's `id` is unique, so an insert of one already taken is
    /// refused, and a write reports how many objects it touched.
    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            exact_row_counts: true,
            insert_conflict: InsertConflict::Refused,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        SqlGrammar::Mongo
    }

    fn quote_identifier(&self, name: &str) -> String {
        tablepro_core::sql_syntax::mongo::ShellValue::string(name).to_string()
    }

    fn placeholder(&self, ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        let column = match target {
            BindTarget::Column(column) => Some(column),
            BindTarget::Pattern | BindTarget::EngineRowId(_) => None,
        };
        let param = tablepro_core::document::bind_param(value, column, None)?;
        Ok(Placeholder::bound(format!("${}", ordinal + 1), param))
    }

    fn literal(&self, value: &Value, column: &ColumnType) -> Result<String, LiteralError> {
        tablepro_core::document::shell_literal(value, column)
    }

    fn escape_like_text(&self, text: &str) -> String {
        text.to_owned()
    }

    fn filter_operators(&self, column: &ColumnInfo) -> &'static [FilterOp] {
        tablepro_core::document::filter_operators(column)
    }

    fn row_window(&self, _order_by: Option<&str>, _limit: u64, _offset: u64) -> String {
        String::new()
    }

    fn row_value_after(&self, _key_sql: &[String], _markers: &[String], _direction: KeysetDirection) -> String {
        String::new()
    }

    fn engine_row_id(&self, _id: EngineRowId) -> Option<String> {
        None
    }

    fn engine_row_id_column(&self, _part: EngineRowIdPart) -> Option<String> {
        None
    }

    fn parse_type(&self, _text: &str) -> Result<ColumnType, TypeSyntaxError> {
        Err(TypeSyntaxError::Invalid)
    }

    fn parse_expression(&self, _text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        Err(ExpressionSyntaxError::Invalid)
    }

    /// A GraphQL query or a REST line carries no password. A console
    /// request that sets an authorization header or an API key is held
    /// back from the history.
    fn history_recording(&self, sql: &str) -> HistoryRecording {
        let lowered = sql.to_ascii_lowercase();
        let carries_secret = ["authorization", "x-api-key", "apikey", "api_key"]
            .iter()
            .any(|needle| lowered.contains(needle));
        match carries_secret {
            true => HistoryRecording::Withhold(WithholdReason::CredentialStatement),
            false => HistoryRecording::Record,
        }
    }

    /// An object a step: a class write is one REST call per object.
    fn insert_batch_limits(&self) -> InsertBatchLimits {
        InsertBatchLimits {
            rows: 1,
            ..InsertBatchLimits::DEFAULT
        }
    }

    fn insert_default_row(&self, _table_sql: &str) -> Option<String> {
        None
    }

    fn reads_missing_as_null(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_console_line_with_an_api_key_is_withheld_from_the_history() {
        assert_eq!(
            WeaviateDialect.history_recording("POST /v1/objects\nX-API-Key: secret"),
            HistoryRecording::Withhold(WithholdReason::CredentialStatement)
        );
        assert_eq!(
            WeaviateDialect.history_recording("GET /v1/objects?class=Article"),
            HistoryRecording::Record
        );
    }

    #[test]
    fn nothing_is_parsed_as_sql() {
        assert!(WeaviateDialect.parse_type("text").is_err());
        assert!(WeaviateDialect.parse_expression("1 + 1").is_err());
        assert_eq!(WeaviateDialect.grammar(), SqlGrammar::Mongo);
    }
}
