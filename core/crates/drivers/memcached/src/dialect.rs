use tablepro_core::column::{ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DatabaseLayout, DialectCapabilities, InsertConflict, KeysetDirection, LiteralError,
    Placeholder, SqlDialect,
};
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::sql_syntax::{ExpressionSyntaxError, HistoryRecording, SqlGrammar, TypeSyntaxError};
use tablepro_core::value::Value;

use crate::command::tokenize;
use crate::protocol::quoted_argument;

/// Memcached has no SQL. The connection still hands out a dialect,
/// because the editor reads its grammar and history check from one, and
/// every SQL builder refuses: the app never pages, filters or saves rows
/// of a key-value engine through them.
#[derive(Debug, Default, Clone, Copy)]
pub struct MemcachedDialect;

impl SqlDialect for MemcachedDialect {
    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            exact_row_counts: true,
            insert_conflict: InsertConflict::Refused,
        }
    }

    // Memcached needs a grammar of its own in core; until then the editor
    // lexes and highlights with Redis's, which splits the same
    // space-separated, quotable arguments. The read-only guard and
    // history check read from `crate::command`, not from the grammar.
    fn grammar(&self) -> SqlGrammar {
        SqlGrammar::Redis
    }

    // One flat keyspace: Memcached has no databases to switch between.
    fn database_layout(&self) -> DatabaseLayout {
        DatabaseLayout::Single
    }

    /// A key as one command argument: as it is where the tokenizer would
    /// read it back whole, in double quotes otherwise.
    fn quote_identifier(&self, name: &str) -> String {
        if matches!(tokenize(name), Ok(tokens) if tokens.len() == 1) {
            return name.to_owned();
        }
        quoted_argument(name.as_bytes())
    }

    fn placeholder(&self, _ordinal: usize, value: Value, _target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        Err(BindError::Unrepresentable {
            expected: "a Memcached command argument",
            found: value.variant_name(),
        })
    }

    fn literal(&self, value: &Value, _column: &ColumnType) -> Result<String, LiteralError> {
        Err(LiteralError::Unrepresentable {
            found: value.variant_name(),
        })
    }

    /// A key search matches a glob, whose wildcards and escape a
    /// backslash escapes.
    fn escape_like_text(&self, text: &str) -> String {
        tablepro_core::keyspace::glob_escape(text)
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

    // No command of the text protocol carries a password of its own.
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
    fn a_key_is_quoted_only_where_the_tokenizer_would_split_it() {
        let dialect = MemcachedDialect;

        assert_eq!(dialect.quote_identifier("user:1"), "user:1");
        assert_eq!(dialect.quote_identifier("a key"), r#""a key""#);
        assert_eq!(dialect.quote_identifier(r#""\xff""#), r#""\xff""#);
    }

    #[test]
    fn nothing_is_bound_or_parsed_as_sql() {
        let dialect = MemcachedDialect;

        assert!(dialect.literal(&Value::Int(1), &ColumnType::unknown()).is_err());
        assert!(dialect.parse_type("integer").is_err());
        assert!(dialect.parse_expression("1 + 1").is_err());
        assert_eq!(dialect.database_layout(), DatabaseLayout::Single);
    }

    #[test]
    fn a_glob_escapes_its_wildcards() {
        assert_eq!(MemcachedDialect.escape_like_text(r"50%_*?[a]\"), r"50%_\*\?\[a\]\\");
    }
}
