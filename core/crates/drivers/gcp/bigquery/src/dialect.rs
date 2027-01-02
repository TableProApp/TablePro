use tablepro_core::column::{ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DialectCapabilities, InsertConflict, KeysetDirection, LikeCase, LikeForm, LiteralError,
    Placeholder, SqlDialect,
};
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::sql_syntax::{
    ExpressionSyntaxError, HistoryRecording, MAX_EXPRESSION_LEN, MAX_TYPE_LEN, SqlGrammar, TypeSyntaxError,
    parse_expression, parse_type,
};
use tablepro_core::value::Value;

/// How BigQuery spells GoogleSQL.
///
/// First pass: it borrows MySQL's grammar for lexing and backtick
/// quoting, which GoogleSQL shares. A dedicated `SqlGrammar::GoogleSql`
/// variant (a core change) would carry GoogleSQL's own keywords, types
/// and credential statements. Values are inlined as literals; BigQuery's
/// query parameters are a later step.
#[derive(Debug, Default, Clone, Copy)]
pub struct BigQueryDialect;

impl SqlDialect for BigQueryDialect {
    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            exact_row_counts: false,
            insert_conflict: InsertConflict::Refused,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        SqlGrammar::MySql
    }

    /// GoogleSQL quotes identifiers in backticks and escapes a backtick or
    /// a backslash with a backslash.
    fn quote_identifier(&self, name: &str) -> String {
        let mut quoted = String::with_capacity(name.len() + 2);
        quoted.push('`');
        for character in name.chars() {
            if matches!(character, '`' | '\\') {
                quoted.push('\\');
            }
            quoted.push(character);
        }
        quoted.push('`');
        quoted
    }

    fn placeholder(&self, _ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        let column = match target {
            BindTarget::Column(column) => Some(&column.column_type),
            BindTarget::Pattern | BindTarget::EngineRowId(_) => None,
        };
        let sql = self
            .literal(&value, column.unwrap_or(&ColumnType::unknown()))
            .map_err(|error| match error {
                LiteralError::Unrepresentable { found } => BindError::Unrepresentable {
                    expected: "a GoogleSQL literal",
                    found,
                },
                LiteralError::Undecodable { reason } => BindError::Undecodable { reason },
            })?;
        Ok(Placeholder::inline(sql))
    }

    fn literal(&self, value: &Value, _column: &ColumnType) -> Result<String, LiteralError> {
        Ok(match value {
            Value::Null => "NULL".to_owned(),
            Value::Bool(flag) => if *flag { "TRUE" } else { "FALSE" }.to_owned(),
            Value::Int32(number) => number.to_string(),
            Value::Int(number) => number.to_string(),
            Value::UInt(number) => number.to_string(),
            Value::Float32(number) => float_literal(f64::from(*number)),
            Value::Float64(number) => float_literal(*number),
            Value::Text(text) => string_literal(text),
            Value::Bytes(bytes) => bytes_literal(bytes),
            // Temporal and other typed values are first-pass gaps: reads
            // decode every cell to text, so a filter value arrives as
            // text, not a date or a timestamp.
            other => {
                return Err(LiteralError::Unrepresentable {
                    found: other.variant_name(),
                });
            }
        })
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

    // GoogleSQL has no ILIKE and no ESCAPE clause: a backslash always escapes a wildcard.
    fn like_predicate(&self, column_sql: &str, pattern_sql: &str, form: LikeForm) -> String {
        let (left, right) = match form.case {
            LikeCase::Insensitive => (format!("LOWER({column_sql})"), format!("LOWER({pattern_sql})")),
            LikeCase::EngineDefault => (column_sql.to_owned(), pattern_sql.to_owned()),
        };
        let operator = if form.negated { "NOT LIKE" } else { "LIKE" };
        format!("{left} {operator} {right}")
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
        let parsed = parse_type(SqlGrammar::MySql, text, MAX_TYPE_LEN)?;
        Ok(ColumnType::untyped_text(parsed.text))
    }

    fn parse_expression(&self, text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        let parsed = parse_expression(SqlGrammar::MySql, text, MAX_EXPRESSION_LEN)?;
        Ok(SqlExpression::from_catalog_text(parsed.text))
    }

    fn history_recording(&self, sql: &str) -> HistoryRecording {
        SqlGrammar::MySql.history_recording(sql)
    }
}

fn float_literal(number: f64) -> String {
    if number.is_nan() {
        "CAST('NaN' AS FLOAT64)".to_owned()
    } else if number.is_infinite() {
        let sign = if number < 0.0 { "-inf" } else { "inf" };
        format!("CAST('{sign}' AS FLOAT64)")
    } else {
        format!("{number:?}")
    }
}

/// A GoogleSQL quoted string: single quotes, backslash escapes for the
/// quote, the backslash and the control characters.
fn string_literal(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('\'');
    for character in text.chars() {
        match character {
            '\'' => quoted.push_str("\\'"),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            other => quoted.push(other),
        }
    }
    quoted.push('\'');
    quoted
}

fn bytes_literal(bytes: &[u8]) -> String {
    let mut quoted = String::with_capacity(bytes.len() * 4 + 3);
    quoted.push_str("b'");
    for byte in bytes {
        quoted.push_str(&format!("\\x{byte:02x}"));
    }
    quoted.push('\'');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_identifier_is_backtick_quoted_and_escaped() {
        assert_eq!(BigQueryDialect.quote_identifier("orders"), "`orders`");
        assert_eq!(BigQueryDialect.quote_identifier("we`ird"), "`we\\`ird`");
    }

    #[test]
    fn a_string_literal_escapes_quotes_and_control_characters() {
        assert_eq!(
            BigQueryDialect
                .literal(&Value::Text("a'b\n".to_owned()), &ColumnType::unknown())
                .unwrap(),
            "'a\\'b\\n'"
        );
    }

    #[test]
    fn a_pattern_folds_case_with_lower_and_escapes_with_a_backslash() {
        assert_eq!(BigQueryDialect.escape_like_text("50%"), "50\\%");
        assert_eq!(
            BigQueryDialect.like_predicate("`a`", "'%x%'", LikeForm::contains_ignoring_case()),
            "LOWER(`a`) LIKE LOWER('%x%')"
        );
        assert_eq!(
            BigQueryDialect.like_predicate("`a`", "'%x%'", LikeForm::contains()),
            "`a` LIKE '%x%'"
        );
    }

    #[test]
    fn scalars_inline_without_a_parameter() {
        let placeholder = BigQueryDialect
            .placeholder(0, Value::Int(7), BindTarget::Pattern)
            .unwrap();
        assert_eq!(placeholder.sql, "7");
        assert!(placeholder.param.is_none());
    }

    #[test]
    fn a_value_with_no_literal_form_is_refused() {
        let refused = BigQueryDialect.placeholder(0, Value::Array(vec![Value::Int(1)]), BindTarget::Pattern);
        assert!(matches!(refused, Err(BindError::Unrepresentable { .. })));
    }

    #[test]
    fn bytes_become_a_hex_byte_string() {
        assert_eq!(
            BigQueryDialect
                .literal(&Value::Bytes(vec![0, 255]), &ColumnType::unknown())
                .unwrap(),
            "b'\\x00\\xff'"
        );
    }
}
