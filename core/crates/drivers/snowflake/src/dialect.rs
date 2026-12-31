use tablepro_core::column::{ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DialectCapabilities, InsertConflict, KeysetDirection, LiteralError, Placeholder, SqlDialect,
};
use tablepro_core::sql_syntax::{
    ExpressionSyntaxError, HistoryRecording, MAX_EXPRESSION_LEN, MAX_TYPE_LEN, SqlGrammar, TypeSyntaxError,
    parse_expression, parse_type,
};
use tablepro_core::value::Value;

// Snowflake reads ANSI SQL, so until it has a grammar of its own it
// lexes and highlights as PostgreSQL does. A Snowflake grammar would add
// a `SqlGrammar` variant, which is a core change the first pass leaves
// out.
const GRAMMAR: SqlGrammar = SqlGrammar::PostgreSql;

/// The column types the structure and completion offer, Snowflake's own.
const DATA_TYPES: &[&str] = &[
    "ARRAY",
    "BINARY",
    "BOOLEAN",
    "DATE",
    "FLOAT",
    "GEOGRAPHY",
    "GEOMETRY",
    "NUMBER",
    "OBJECT",
    "TEXT",
    "TIME",
    "TIMESTAMP_LTZ",
    "TIMESTAMP_NTZ",
    "TIMESTAMP_TZ",
    "VARBINARY",
    "VARCHAR",
    "VARIANT",
];

#[derive(Debug)]
pub struct SnowflakeDialect;

impl SqlDialect for SnowflakeDialect {
    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            // Snowflake enforces no constraints, so its affected count is
            // not proof a save changed the row the person saw. A probe
            // runs first instead.
            exact_row_counts: false,
            insert_conflict: InsertConflict::Refused,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        GRAMMAR
    }

    fn data_types(&self) -> &'static [&'static str] {
        DATA_TYPES
    }

    fn quote_identifier(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }

    fn placeholder(&self, _ordinal: usize, value: Value, _target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        literal(&value)
            .map(Placeholder::inline)
            .map_err(|_| BindError::Unrepresentable {
                expected: "a Snowflake value",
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
                .filter(|clause| !clause.trim().is_empty())
                .map_or_else(String::new, |clause| format!(" ORDER BY {clause}"))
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

    fn engine_row_id(&self, _id: tablepro_core::meta::EngineRowId) -> Option<String> {
        None
    }

    fn engine_row_id_column(&self, _part: tablepro_core::meta::EngineRowIdPart) -> Option<String> {
        None
    }

    fn parse_type(&self, text: &str) -> Result<ColumnType, TypeSyntaxError> {
        Ok(ColumnType::untyped_text(parse_type(GRAMMAR, text, MAX_TYPE_LEN)?.text))
    }

    fn parse_expression(&self, text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        Ok(SqlExpression::from_catalog_text(
            parse_expression(GRAMMAR, text, MAX_EXPRESSION_LEN)?.text,
        ))
    }

    fn history_recording(&self, sql: &str) -> HistoryRecording {
        GRAMMAR.history_recording(sql)
    }
}

pub(crate) fn literal(value: &Value) -> Result<String, LiteralError> {
    match value {
        Value::Null => Ok("NULL".to_owned()),
        Value::Bool(flag) => Ok(if *flag { "TRUE" } else { "FALSE" }.to_owned()),
        Value::Int32(value) => Ok(value.to_string()),
        Value::Int(value) => Ok(value.to_string()),
        Value::UInt(value) => Ok(value.to_string()),
        Value::Float32(value) if value.is_finite() => Ok(value.to_string()),
        Value::Float64(value) if value.is_finite() => Ok(value.to_string()),
        Value::Text(text) => Ok(quote_text(text)),
        // Snowflake has no X'..' literal; a binary value is a hex string
        // cast to BINARY.
        Value::Bytes(bytes) => Ok(format!(
            "TO_BINARY('{}', 'HEX')",
            tablepro_core::hex::encode_lower(bytes)
        )),
        other => tablepro_core::export::value_to_text(other)
            .map(|text| quote_text(&text))
            .ok_or(LiteralError::Unrepresentable {
                found: other.variant_name(),
            }),
    }
}

pub(crate) fn quote_text(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_and_values_quote_the_snowflake_way() {
        let dialect = SnowflakeDialect;

        assert_eq!(dialect.quote_identifier("a\"b"), "\"a\"\"b\"");
        assert_eq!(literal(&Value::Text("O'Brien".to_owned())).unwrap(), "'O''Brien'");
        assert_eq!(
            literal(&Value::Bytes(vec![0, 15, 255])).unwrap(),
            "TO_BINARY('000fff', 'HEX')"
        );
        assert_eq!(literal(&Value::Bool(true)).unwrap(), "TRUE");
        assert_eq!(dialect.escape_like_text("50%_!"), "50!%!_!!");
    }

    #[test]
    fn a_row_window_orders_then_limits() {
        let dialect = SnowflakeDialect;

        assert_eq!(dialect.row_window(None, 25, 50), " LIMIT 25 OFFSET 50");
        assert_eq!(
            dialect.row_window(Some("\"ID\" DESC"), 25, 50),
            " ORDER BY \"ID\" DESC LIMIT 25 OFFSET 50"
        );
    }

    #[test]
    fn the_dialect_does_not_claim_exact_row_counts() {
        assert!(!SqlDialect::capabilities(&SnowflakeDialect).exact_row_counts);
    }
}
