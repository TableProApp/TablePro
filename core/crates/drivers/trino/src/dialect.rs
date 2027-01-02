use tablepro_core::ServerInfo;
use tablepro_core::column::{ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DatabaseLayout, DialectCapabilities, InsertConflict, KeysetDirection, LikeForm,
    LiteralError, Placeholder, SqlDialect,
};
use tablepro_core::export::value_to_text;
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::sql_syntax::{
    ExpressionSyntaxError, HistoryRecording, MAX_EXPRESSION_LEN, MAX_TYPE_LEN, SqlGrammar, TypeSyntaxError,
    parse_expression, parse_type,
};
use tablepro_core::value::{Temporal, Value};

/// How Trino spells the SQL the app generates.
///
/// Trino reads ANSI SQL: identifiers in double quotes, strings in single
/// quotes, binary as `X'..'`. Values are written inline rather than bound,
/// because the client's server-side parameters need the prepared-statement
/// dance and the coordinator parses a literal the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrinoDialect {
    major: u32,
}

impl TrinoDialect {
    pub fn new(server: &ServerInfo) -> Self {
        Self { major: server.major }
    }

    pub fn version(&self) -> u32 {
        self.major
    }
}

impl SqlDialect for TrinoDialect {
    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            exact_row_counts: false,
            insert_conflict: InsertConflict::Refused,
        }
    }

    // Trino has no grammar of its own in core yet; its SQL is ANSI, which
    // the PostgreSQL rules lex and split well enough for the editor.
    fn grammar(&self) -> SqlGrammar {
        SqlGrammar::PostgreSql
    }

    fn database_layout(&self) -> DatabaseLayout {
        DatabaseLayout::AsSchemas
    }

    fn takes_parameters(&self, _sql: &str) -> bool {
        false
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

    fn placeholder(&self, _ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        let column_type = match target {
            BindTarget::EngineRowId(_) => {
                return Err(BindError::Unrepresentable {
                    expected: "a Trino value",
                    found: "an engine row address",
                });
            }
            BindTarget::Pattern => ColumnType::untyped_text("varchar"),
            BindTarget::Column(column) => column.column_type.clone(),
        };
        let sql = self
            .literal(&value, &column_type)
            .map_err(|_| BindError::Unrepresentable {
                expected: "a Trino literal",
                found: value.variant_name(),
            })?;
        Ok(Placeholder::inline(sql))
    }

    fn literal(&self, value: &Value, _column: &ColumnType) -> Result<String, LiteralError> {
        literal(value)
    }

    fn escape_like_text(&self, text: &str) -> String {
        let mut escaped = String::with_capacity(text.len());
        for character in text.chars() {
            if matches!(character, '!' | '%' | '_') {
                escaped.push('!');
            }
            escaped.push(character);
        }
        escaped
    }

    // Trino has no ILIKE, so a case-insensitive match folds both sides
    // with lower().
    fn like_predicate(&self, column_sql: &str, pattern_sql: &str, form: LikeForm) -> String {
        use tablepro_core::dialect::LikeCase;
        let (left, right) = match form.case {
            LikeCase::EngineDefault => (column_sql.to_owned(), pattern_sql.to_owned()),
            LikeCase::Insensitive => (format!("lower({column_sql})"), format!("lower({pattern_sql})")),
        };
        let operator = if form.negated { "NOT LIKE" } else { "LIKE" };
        match form.escaped {
            true => format!("{left} {operator} {right} ESCAPE '!'"),
            false => format!("{left} {operator} {right}"),
        }
    }

    fn row_window(&self, order_by: Option<&str>, limit: u64, offset: u64) -> String {
        let tail = format!(" OFFSET {offset} LIMIT {limit}");
        match order_by.map(str::trim).filter(|order| !order.is_empty()) {
            Some(order) => format!(" ORDER BY {order}{tail}"),
            None => tail,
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
        let parsed = parse_type(SqlGrammar::PostgreSql, text, MAX_TYPE_LEN)?;
        Ok(ColumnType::untyped_text(parsed.text))
    }

    fn parse_expression(&self, text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        let parsed = parse_expression(SqlGrammar::PostgreSql, text, MAX_EXPRESSION_LEN)?;
        Ok(SqlExpression::from_catalog_text(parsed.text))
    }

    fn history_recording(&self, sql: &str) -> HistoryRecording {
        SqlGrammar::PostgreSql.history_recording(sql)
    }
}

fn quoted(text: &str) -> String {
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
    Ok(match value {
        Value::Null => "NULL".to_owned(),
        Value::Bool(flag) => if *flag { "TRUE" } else { "FALSE" }.to_owned(),
        Value::Int32(int) => int.to_string(),
        Value::Int(int) => int.to_string(),
        Value::UInt(int) => int.to_string(),
        Value::WideInt(int) => int.to_string(),
        Value::Float32(float) => float_literal(f64::from(*float)),
        Value::Float64(float) => float_literal(*float),
        Value::Decimal(decimal) if decimal.is_finite() => decimal.to_string(),
        Value::Bytes(bytes) => format!("X'{}'", tablepro_core::hex::encode_lower(bytes)),
        Value::Text(text) => quoted(text),
        Value::Array(values) => {
            let items = values.iter().map(literal).collect::<Result<Vec<_>, _>>()?;
            format!("ARRAY[{}]", items.join(", "))
        }
        Value::Date(Temporal::Infinity | Temporal::NegInfinity)
        | Value::Timestamp(Temporal::Infinity | Temporal::NegInfinity)
        | Value::TimestampTz(Temporal::Infinity | Temporal::NegInfinity) => {
            return Err(LiteralError::Unrepresentable {
                found: value.variant_name(),
            });
        }
        Value::Undecodable(undecodable) => {
            return Err(LiteralError::Undecodable {
                reason: format!("{:?}", undecodable.reason),
            });
        }
        Value::Other(other) => quoted(&other.text),
        other => match value_to_text(other) {
            Some(text) => quoted(&text),
            None => {
                return Err(LiteralError::Unrepresentable {
                    found: other.variant_name(),
                });
            }
        },
    })
}

/// Trino's words for the non-finite floats.
fn float_literal(value: f64) -> String {
    if value.is_nan() {
        return "nan()".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-infinity()"
        } else {
            "infinity()"
        }
        .to_owned();
    }
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialect() -> TrinoDialect {
        TrinoDialect::new(&ServerInfo::new("Trino", "435", 435, 0, 0))
    }

    #[test]
    fn identifiers_double_quote_and_double_an_inner_quote() {
        assert_eq!(dialect().quote_identifier("plain"), "\"plain\"");
        assert_eq!(dialect().quote_identifier("a\"b"), "\"a\"\"b\"");
    }

    #[test]
    fn literals_quote_text_and_hex_bytes() {
        assert_eq!(literal(&Value::Text("it's".to_owned())), Ok("'it''s'".to_owned()));
        assert_eq!(literal(&Value::Bytes(vec![0x00, 0xff])), Ok("X'00ff'".to_owned()));
        assert_eq!(literal(&Value::Bool(true)), Ok("TRUE".to_owned()));
        assert_eq!(literal(&Value::Float64(f64::INFINITY)), Ok("infinity()".to_owned()));
        assert_eq!(
            literal(&Value::Array(vec![Value::Int(1), Value::Text("a".to_owned())])),
            Ok("ARRAY[1, 'a']".to_owned())
        );
    }

    #[test]
    fn a_page_window_offsets_then_limits() {
        assert_eq!(
            dialect().row_window(Some("\"a\""), 50, 100),
            " ORDER BY \"a\" OFFSET 100 LIMIT 50"
        );
        assert_eq!(dialect().row_window(None, 50, 0), " OFFSET 0 LIMIT 50");
    }

    #[test]
    fn like_folds_case_with_lower_since_trino_has_no_ilike() {
        let insensitive = LikeForm::insensitive(false);
        assert_eq!(
            dialect().like_predicate("\"a\"", "'x'", insensitive),
            "lower(\"a\") LIKE lower('x')"
        );
        assert_eq!(
            dialect().like_predicate("\"a\"", "'x'", LikeForm::contains_ignoring_case()),
            "lower(\"a\") LIKE lower('x') ESCAPE '!'"
        );
    }

    #[test]
    fn a_pattern_binds_as_an_inline_literal() {
        let placeholder = dialect()
            .placeholder(0, Value::Text("50!%".to_owned()), BindTarget::Pattern)
            .expect("a pattern");
        assert_eq!(placeholder, Placeholder::inline("'50!%'"));
    }
}
