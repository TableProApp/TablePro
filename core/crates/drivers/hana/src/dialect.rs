use tablepro_core::column::{ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DialectCapabilities, InsertConflict, KeysetDirection, LikeCase, LikeForm, LiteralError,
    Placeholder, SqlDialect,
};
use tablepro_core::sql_syntax::{
    ExpressionSyntaxError, HistoryRecording, MAX_EXPRESSION_LEN, MAX_TYPE_LEN, SqlGrammar, TypeSyntaxError,
    parse_expression, parse_type,
};
use tablepro_core::value::Value;

// SAP HANA Cloud's column types that an on-premise HANA 2.0 also takes.
const DATA_TYPES: &[&str] = &[
    "BIGINT",
    "BLOB",
    "BOOLEAN",
    "CLOB",
    "DATE",
    "DECIMAL",
    "DOUBLE",
    "FLOAT",
    "INTEGER",
    "NCLOB",
    "NVARCHAR",
    "REAL",
    "SECONDDATE",
    "SMALLDECIMAL",
    "SMALLINT",
    "ST_GEOMETRY",
    "ST_POINT",
    "TIME",
    "TIMESTAMP",
    "TINYINT",
    "VARBINARY",
    "VARCHAR",
];

#[derive(Debug)]
pub struct HanaDialect;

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
    fn data_types(&self) -> &'static [&'static str] {
        DATA_TYPES
    }
    fn storage_limits_column_types(&self) -> bool {
        true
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
    // HANA has no ILIKE.
    fn like_predicate(&self, column_sql: &str, pattern_sql: &str, form: LikeForm) -> String {
        let (left, right) = match form.case {
            LikeCase::Insensitive => (format!("LOWER({column_sql})"), format!("LOWER({pattern_sql})")),
            LikeCase::EngineDefault => (column_sql.to_owned(), pattern_sql.to_owned()),
        };
        let operator = if form.negated { "NOT LIKE" } else { "LIKE" };
        match form.escaped {
            true => format!("{left} {operator} {right} ESCAPE '!'"),
            false => format!("{left} {operator} {right}"),
        }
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
    fn engine_row_id(&self, _id: tablepro_core::meta::EngineRowId) -> Option<String> {
        None
    }
    fn engine_row_id_column(&self, _part: tablepro_core::meta::EngineRowIdPart) -> Option<String> {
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

pub(crate) fn literal(value: &Value) -> Result<String, LiteralError> {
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

pub(crate) fn quote_text(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

#[cfg(test)]
mod tests {
    use tablepro_core::sql_syntax::ColumnSlot;

    use super::*;

    #[test]
    fn dialect_quotes_hana_identifiers_and_values() {
        let dialect = HanaDialect;

        assert_eq!(dialect.quote_identifier("a\"b"), "\"a\"\"b\"");
        assert_eq!(literal(&Value::Text("O'Brien".to_owned())).unwrap(), "'O''Brien'");
        assert_eq!(literal(&Value::Bytes(vec![0, 15, 255])).unwrap(), "X'000fff'");
        assert_eq!(dialect.escape_like_text("50%_!"), "50!%!_!!");
    }

    #[test]
    fn a_pattern_folds_case_with_lower() {
        assert_eq!(
            HanaDialect.like_predicate("\"a\"", "'%x%'", LikeForm::contains_ignoring_case()),
            "LOWER(\"a\") LIKE LOWER('%x%') ESCAPE '!'"
        );
        assert_eq!(
            HanaDialect.like_predicate("\"a\"", "'x'", LikeForm::insensitive(false)),
            "LOWER(\"a\") LIKE LOWER('x')"
        );
    }

    #[test]
    fn a_column_is_offered_hana_types_and_not_sql_servers() {
        let types = HanaDialect.data_types();

        for hana in ["SECONDDATE", "NVARCHAR", "SMALLDECIMAL", "TIMESTAMP"] {
            assert!(types.contains(&hana), "{hana}");
        }
        for sql_server in ["DATETIME2", "DATETIMEOFFSET", "UNIQUEIDENTIFIER", "NTEXT", "MONEY"] {
            assert!(!types.contains(&sql_server), "{sql_server}");
        }
    }

    #[test]
    fn a_row_table_column_is_offered_no_spatial_type() {
        let row_store = ColumnSlot {
            row_store: true,
            ..ColumnSlot::NEW
        };

        let types: Vec<&str> = row_store
            .types(HanaDialect.grammar(), HanaDialect.data_types())
            .collect();

        assert!(types.contains(&"NVARCHAR"));
        assert!(!types.iter().any(|data_type| data_type.starts_with("ST_")), "{types:?}");
        assert!(HanaDialect.data_types().contains(&"ST_POINT"));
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
