use tablepro_core::column::{ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DatabaseLayout, DialectCapabilities, InsertConflict, KeysetDirection, LiteralError,
    Placeholder, SqlDialect,
};
use tablepro_core::meta::{EngineRowId, EngineRowIdPart, TableRef};
use tablepro_core::sql_syntax::{ExpressionSyntaxError, HistoryRecording, SqlGrammar, TypeSyntaxError};
use tablepro_core::value::Value;

use crate::influxql;

/// InfluxQL, as the grid and the sidebar build it. A measurement reads
/// through a fully-qualified name, so the database rides in the `FROM` and
/// no request names a database apart from it.
///
/// InfluxDB has no row identity and no row-level write, so nothing binds,
/// nothing sets a default, and the save builders refuse. The engine's
/// time ordering is fixed, so paging is `OFFSET`.
#[derive(Debug, Default, Clone, Copy)]
pub struct InfluxDialect;

impl SqlDialect for InfluxDialect {
    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            // A count scans, so a paginator's estimate is never exact.
            exact_row_counts: false,
            insert_conflict: InsertConflict::Refused,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        // Needs `SqlGrammar::Influx` in core/crates/core/src/sql_syntax,
        // which the lead adds when the group branch lands the grammar
        // module (see this driver's docs page).
        SqlGrammar::Influx
    }

    // Each InfluxDB database is a schema the one connection reads.
    fn database_layout(&self) -> DatabaseLayout {
        DatabaseLayout::AsSchemas
    }

    fn quote_identifier(&self, name: &str) -> String {
        influxql::quote_identifier(name)
    }

    /// A database's measurement names both parts, with the default
    /// retention policy left empty: `"db".."measurement"`.
    fn qualify(&self, table: &TableRef) -> String {
        match &table.schema {
            Some(database) => format!(
                "{}..{}",
                influxql::quote_identifier(database),
                influxql::quote_identifier(&table.name)
            ),
            None => influxql::quote_identifier(&table.name),
        }
    }

    fn placeholder(&self, _ordinal: usize, value: Value, _target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        Err(BindError::Unrepresentable {
            expected: "an InfluxQL value",
            found: value.variant_name(),
        })
    }

    fn literal(&self, value: &Value, _column: &ColumnType) -> Result<String, LiteralError> {
        match value {
            Value::Null => Ok("null".to_owned()),
            Value::Bool(flag) => Ok(flag.to_string()),
            Value::Int(number) => Ok(number.to_string()),
            Value::UInt(number) => Ok(number.to_string()),
            Value::Float64(number) => Ok(number.to_string()),
            Value::Text(text) => Ok(influxql::quote_literal(text)),
            other => Err(LiteralError::Unrepresentable {
                found: other.variant_name(),
            }),
        }
    }

    /// Filters build on regular expressions, so the text of a LIKE goes
    /// through unchanged in this first pass.
    fn escape_like_text(&self, text: &str) -> String {
        text.to_owned()
    }

    fn row_window(&self, _order_by: Option<&str>, limit: u64, offset: u64) -> String {
        // InfluxDB orders by time on its own; a user ORDER BY of another
        // column is refused by the server, so it is left out here.
        format!(" LIMIT {limit} OFFSET {offset}")
    }

    /// No stable key to page by, so the grid pages with `OFFSET` instead.
    fn row_value_after(&self, _key_sql: &[String], _markers: &[String], _direction: KeysetDirection) -> String {
        String::new()
    }

    fn engine_row_id(&self, _id: EngineRowId) -> Option<String> {
        None
    }

    fn engine_row_id_column(&self, _part: EngineRowIdPart) -> Option<String> {
        None
    }

    /// The Structure tab is off, so no type is parsed.
    fn parse_type(&self, _text: &str) -> Result<ColumnType, TypeSyntaxError> {
        Err(TypeSyntaxError::Invalid)
    }

    fn parse_expression(&self, _text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        Err(ExpressionSyntaxError::Invalid)
    }

    fn history_recording(&self, sql: &str) -> HistoryRecording {
        crate::history::history_recording(sql)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_measurement_names_its_database_and_the_default_retention_policy() {
        let qualified = InfluxDialect.qualify(&TableRef::new(Some("mydb".to_owned()), "cpu"));
        assert_eq!(qualified, r#""mydb".."cpu""#);
        assert_eq!(InfluxDialect.qualify(&TableRef::unqualified("cpu")), r#""cpu""#);
    }

    #[test]
    fn a_page_is_an_offset_window() {
        assert_eq!(InfluxDialect.row_window(None, 50, 100), " LIMIT 50 OFFSET 100");
        assert_eq!(InfluxDialect.row_window(Some("x"), 50, 0), " LIMIT 50 OFFSET 0");
    }

    #[test]
    fn a_text_value_is_a_single_quoted_literal() {
        let literal = InfluxDialect
            .literal(&Value::Text("it's".to_owned()), &ColumnType::unknown())
            .expect("a literal");
        assert_eq!(literal, r"'it\'s'");
        assert!(InfluxDialect.literal(&Value::Int(7), &ColumnType::unknown()).is_ok());
    }

    #[test]
    fn nothing_binds_and_no_type_parses() {
        assert!(
            InfluxDialect
                .placeholder(0, Value::Int(1), BindTarget::Pattern)
                .is_err()
        );
        assert!(InfluxDialect.parse_type("float").is_err());
        assert_eq!(InfluxDialect.database_layout(), DatabaseLayout::AsSchemas);
    }
}
