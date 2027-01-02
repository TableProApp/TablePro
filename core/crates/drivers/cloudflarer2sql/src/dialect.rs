//! How R2 SQL spells the SQL the app generates.
//!
//! R2 SQL's grammar is Apache DataFusion's, close to PostgreSQL:
//! double-quoted identifiers, `TRUE`/`FALSE`, `LIKE`, `ILIKE` and
//! `LIMIT`/`OFFSET` paging. There is no dedicated grammar variant yet, so
//! it reuses the PostgreSQL grammar for lexing and history. The API takes
//! no bound parameters, so every value is written inline as a literal.
//!
//! How it reads comments is not documented and was not measured. Nothing
//! it runs writes, whatever a comment holds.

use tablepro_core::column::{ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DialectCapabilities, InsertConflict, KeysetDirection, LikeCase, LikeForm, LiteralError,
    Placeholder, SqlDialect,
};
use tablepro_core::export::value_to_text;
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::sql_syntax::{
    ExpressionSyntaxError, HistoryRecording, MAX_EXPRESSION_LEN, MAX_TYPE_LEN, SqlGrammar, TypeSyntaxError,
    parse_expression, parse_type,
};
use tablepro_core::value::Value;

use crate::value_map;

/// The dialect for one R2 SQL connection. It carries no server version,
/// since the API names none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CloudflareR2SqlDialect;

impl SqlDialect for CloudflareR2SqlDialect {
    fn capabilities(&self) -> DialectCapabilities {
        // There are no writes, so no INSERT ever runs; the value is set to
        // the safe default.
        DialectCapabilities {
            exact_row_counts: false,
            insert_conflict: InsertConflict::Refused,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        SqlGrammar::CloudflareR2Sql
    }

    fn quote_identifier(&self, name: &str) -> String {
        let mut quoted = String::with_capacity(name.len() + 2);
        quoted.push('"');
        for character in name.chars() {
            if character == '"' {
                quoted.push('"');
            }
            quoted.push(character);
        }
        quoted.push('"');
        quoted
    }

    fn takes_parameters(&self, _sql: &str) -> bool {
        false
    }

    /// The API binds nothing, so every value is written inline.
    fn placeholder(&self, _ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        let sql = match target {
            BindTarget::Pattern => string_literal(&text_of(&value)),
            BindTarget::Column(column) => {
                self.literal(&value, &column.column_type)
                    .map_err(|_| BindError::Unrepresentable {
                        expected: "a value with an R2 SQL literal form",
                        found: value.variant_name(),
                    })?
            }
            BindTarget::EngineRowId(_) => {
                return Err(BindError::Unrepresentable {
                    expected: "an R2 SQL value",
                    found: "an engine row address",
                });
            }
        };
        Ok(Placeholder::inline(sql))
    }

    fn literal(&self, value: &Value, _column: &ColumnType) -> Result<String, LiteralError> {
        literal(value)
    }

    fn escape_like_text(&self, text: &str) -> String {
        let mut escaped = String::with_capacity(text.len());
        for character in text.chars() {
            if matches!(character, '\\' | '%' | '_') {
                escaped.push('\\');
            }
            escaped.push(character);
        }
        escaped
    }

    // DataFusion escapes a wildcard with a backslash and takes no other character in an ESCAPE clause.
    fn like_predicate(&self, column_sql: &str, pattern_sql: &str, form: LikeForm) -> String {
        let operator = match (form.negated, form.case) {
            (false, LikeCase::EngineDefault) => "LIKE",
            (true, LikeCase::EngineDefault) => "NOT LIKE",
            (false, LikeCase::Insensitive) => "ILIKE",
            (true, LikeCase::Insensitive) => "NOT ILIKE",
        };
        format!("{column_sql} {operator} {pattern_sql}")
    }

    fn row_window(&self, order_by: Option<&str>, limit: u64, offset: u64) -> String {
        match order_by.map(str::trim).filter(|order| !order.is_empty()) {
            Some(order) => format!(" ORDER BY {order} LIMIT {limit} OFFSET {offset}"),
            None => format!(" LIMIT {limit} OFFSET {offset}"),
        }
    }

    fn row_value_after(&self, key_sql: &[String], markers: &[String], direction: KeysetDirection) -> String {
        format!(
            "({}) {} ({})",
            key_sql.join(", "),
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
        let parsed = parse_type(SqlGrammar::CloudflareR2Sql, text, MAX_TYPE_LEN)?;
        Ok(value_map::column_type(&parsed.text))
    }

    fn parse_expression(&self, text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        let parsed = parse_expression(SqlGrammar::CloudflareR2Sql, text, MAX_EXPRESSION_LEN)?;
        Ok(SqlExpression::from_catalog_text(parsed.text))
    }

    fn history_recording(&self, sql: &str) -> HistoryRecording {
        // The token travels in the HTTP header, never in SQL, so nothing a
        // user types carries a secret; the grammar's rules still hold.
        SqlGrammar::CloudflareR2Sql.history_recording(sql)
    }
}

/// A value's text, for a LIKE pattern. The value is already the pattern
/// text the filter built.
fn text_of(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        other => value_to_text(other).unwrap_or_default(),
    }
}

fn string_literal(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('\'');
    for character in text.chars() {
        if character == '\'' {
            quoted.push('\'');
        }
        quoted.push(character);
    }
    quoted.push('\'');
    quoted
}

fn literal(value: &Value) -> Result<String, LiteralError> {
    match value {
        Value::Null => Ok("NULL".to_owned()),
        Value::Bool(flag) => Ok(if *flag { "TRUE" } else { "FALSE" }.to_owned()),
        Value::Int32(int) => Ok(int.to_string()),
        Value::Int(int) => Ok(int.to_string()),
        Value::UInt(int) => Ok(int.to_string()),
        // A float with no SQL form (NaN, infinity) has no literal.
        Value::Float32(float) if float.is_finite() => numeric(value),
        Value::Float64(float) if float.is_finite() => numeric(value),
        Value::Float32(_) | Value::Float64(_) => Err(unrepresentable(value)),
        Value::WideInt(_) | Value::Decimal(_) => numeric(value),
        Value::Bytes(bytes) => Ok(format!("X'{}'", tablepro_core::hex::encode_lower(bytes))),
        Value::Text(text) => Ok(string_literal(text)),
        Value::Undecodable(undecodable) => Err(LiteralError::Undecodable {
            reason: format!("{:?}", undecodable.reason),
        }),
        // Dates, times, timestamps, UUIDs and the rest write as the text
        // the server would read back, quoted.
        other => match value_to_text(other) {
            Some(text) => Ok(string_literal(&text)),
            None => Err(unrepresentable(other)),
        },
    }
}

/// A number written bare, from its exact text.
fn numeric(value: &Value) -> Result<String, LiteralError> {
    value_to_text(value).ok_or_else(|| unrepresentable(value))
}

fn unrepresentable(value: &Value) -> LiteralError {
    LiteralError::Unrepresentable {
        found: value.variant_name(),
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::column::{ColumnInfo, ColumnType};

    use super::*;

    #[test]
    fn identifiers_are_double_quoted_and_embedded_quotes_doubled() {
        let dialect = CloudflareR2SqlDialect;

        assert_eq!(dialect.quote_identifier("orders"), "\"orders\"");
        assert_eq!(dialect.quote_identifier("a\"b"), "\"a\"\"b\"");
    }

    #[test]
    fn values_are_written_inline_because_the_api_binds_nothing() {
        let dialect = CloudflareR2SqlDialect;

        assert!(!dialect.takes_parameters("SELECT 1"));
        let placeholder = dialect
            .placeholder(0, Value::Int(7), BindTarget::Column(&column()))
            .expect("a literal");
        assert_eq!(placeholder, Placeholder::inline("7"));
        assert!(placeholder.param.is_none());
    }

    #[test]
    fn a_pattern_takes_no_escape_clause() {
        let dialect = CloudflareR2SqlDialect;

        assert_eq!(dialect.escape_like_text("50%"), "50\\%");
        assert_eq!(
            dialect.like_predicate("\"a\"", "'%x%'", LikeForm::contains_ignoring_case()),
            "\"a\" ILIKE '%x%'"
        );
    }

    #[test]
    fn literals_quote_text_and_render_bytes_as_hex() {
        assert_eq!(literal(&Value::Text("it's".to_owned())), Ok("'it''s'".to_owned()));
        assert_eq!(literal(&Value::Bool(true)), Ok("TRUE".to_owned()));
        assert_eq!(literal(&Value::Bytes(vec![0x00, 0xff])), Ok("X'00ff'".to_owned()));
        assert_eq!(literal(&Value::Null), Ok("NULL".to_owned()));
    }

    #[test]
    fn like_text_escapes_the_wildcards() {
        assert_eq!(CloudflareR2SqlDialect.escape_like_text("a%_\\"), "a\\%\\_\\\\");
    }

    #[test]
    fn a_page_window_uses_limit_and_offset() {
        assert_eq!(
            CloudflareR2SqlDialect.row_window(Some("\"id\""), 50, 100),
            " ORDER BY \"id\" LIMIT 50 OFFSET 100"
        );
    }

    fn column() -> ColumnInfo {
        ColumnInfo {
            name: "c".to_owned(),
            column_type: ColumnType::untyped_text("BIGINT"),
            nullable: true,
            primary_key: false,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: tablepro_core::column::ColumnDefault::None,
            comment: None,
        }
    }
}
