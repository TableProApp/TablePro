use tablepro_core::column::{ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DialectCapabilities, InsertConflict, KeysetDirection, LiteralError, Placeholder, SqlDialect,
};
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::sql_syntax::{ExpressionSyntaxError, HistoryRecording, SqlGrammar, TypeSyntaxError};
use tablepro_core::value::Value;

/// Kafka has no SQL. The connection still hands out a dialect, because
/// the editor reads its grammar and its history check from one, and every
/// SQL builder refuses: the app never pages, filters or saves a topic
/// through them. A topic's message window is read by the connection's own
/// calls.
#[derive(Debug, Default, Clone, Copy)]
pub struct KafkaDialect;

impl SqlDialect for KafkaDialect {
    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            exact_row_counts: false,
            insert_conflict: InsertConflict::Refused,
        }
    }

    // This pass opens no console, so no grammar is ever used to split or
    // highlight text. It borrows Redis's, which like Kafka's is a non-SQL
    // command grammar, so `is_sql()` is false and every SQL builder
    // refuses. A dedicated `SqlGrammar::Kafka` lands with the console.
    fn grammar(&self) -> SqlGrammar {
        SqlGrammar::Redis
    }

    fn quote_identifier(&self, name: &str) -> String {
        name.to_owned()
    }

    fn placeholder(&self, _ordinal: usize, value: Value, _target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        Err(BindError::Unrepresentable {
            expected: "a Kafka value",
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

    // Browsing carries no secret, and the first pass runs no editor, so
    // every read is safe to keep. A later editor pass adds the credential
    // rules in `sql_syntax::kafka`.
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
        let dialect = KafkaDialect;

        assert!(dialect.literal(&Value::Int(1), &ColumnType::unknown()).is_err());
        assert!(dialect.parse_type("integer").is_err());
        assert!(dialect.parse_expression("1 + 1").is_err());
        assert!(!dialect.grammar().is_sql(), "a topic console is not SQL");
    }

    #[test]
    fn a_browse_read_is_kept_in_the_history() {
        assert_eq!(
            KafkaDialect.history_recording("topic messages"),
            HistoryRecording::Record
        );
    }
}
