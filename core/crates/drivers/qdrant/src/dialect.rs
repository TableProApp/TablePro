use tablepro_core::column::{ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DatabaseLayout, DialectCapabilities, InsertConflict, KeysetDirection, LiteralError,
    Placeholder, SqlDialect,
};
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::sql_syntax::{ExpressionSyntaxError, HistoryRecording, SqlGrammar, TypeSyntaxError};
use tablepro_core::value::Value;

/// Qdrant has no SQL. A collection's page, count, export and saves are
/// the engine's own REST calls, built in the driver, so every SQL
/// fragment below writes nothing. The connection still hands out a
/// dialect, because the editor reads its grammar and its history check
/// from one.
///
/// Grammar: `SqlGrammar::Mongo` is a placeholder. The editor's REST
/// console and the history want a dedicated `SqlGrammar::Qdrant` variant
/// with a `sql_syntax::qdrant` module (a splitter, a read/write
/// classifier and a highlighter); that is a shared-core change the group
/// branch lands. Until then the editor splits console text by mongo-shell
/// rules, and core's document browse and save builders target the mongo
/// shell rather than Qdrant REST, so the grid's structured browse and
/// save do not work. The driver's own console reads and writes and its
/// catalogue do not depend on the grammar.
#[derive(Debug, Default, Clone, Copy)]
pub struct QdrantDialect;

impl SqlDialect for QdrantDialect {
    /// A point upsert with an id that exists overwrites it, and Qdrant
    /// reports an operation's status, not a per-row count, so a save
    /// proves itself by a probe rather than an affected count.
    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            exact_row_counts: false,
            insert_conflict: InsertConflict::Replaced,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        SqlGrammar::Mongo
    }

    /// Collections sit under one group, shown as the only schema.
    fn database_layout(&self) -> DatabaseLayout {
        DatabaseLayout::AsSchemas
    }

    /// A collection or field name as a JSON string, for a request a copy
    /// or an export runs again.
    fn quote_identifier(&self, name: &str) -> String {
        serde_json::to_string(name).unwrap_or_else(|_| format!("{name:?}"))
    }

    fn placeholder(&self, _ordinal: usize, value: Value, _target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        Err(BindError::Unrepresentable {
            expected: "a Qdrant REST value",
            found: value.variant_name(),
        })
    }

    fn literal(&self, value: &Value, _column: &ColumnType) -> Result<String, LiteralError> {
        Err(LiteralError::Unrepresentable {
            found: value.variant_name(),
        })
    }

    fn escape_like_text(&self, text: &str) -> String {
        text.to_owned()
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

    /// Qdrant's API key travels in the `api-key` header, never in the
    /// console text a run records, so nothing in a request is withheld.
    fn history_recording(&self, _sql: &str) -> HistoryRecording {
        HistoryRecording::Record
    }

    fn insert_default_row(&self, _table_sql: &str) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_bound_or_parsed_as_sql() {
        let dialect = QdrantDialect;

        assert!(dialect.literal(&Value::Int(1), &ColumnType::unknown()).is_err());
        assert!(dialect.parse_type("integer").is_err());
        assert!(dialect.parse_expression("1 + 1").is_err());
    }

    #[test]
    fn a_name_is_a_json_string() {
        assert_eq!(QdrantDialect.quote_identifier("my docs"), r#""my docs""#);
        assert_eq!(QdrantDialect.quote_identifier("a\"b"), r#""a\"b""#);
    }

    #[test]
    fn a_save_proves_itself_by_a_probe_not_an_affected_count() {
        assert!(!QdrantDialect.capabilities().exact_row_counts);
        assert_eq!(QdrantDialect.capabilities().insert_conflict, InsertConflict::Replaced);
    }
}
