use tablepro_core::column::{ColumnInfo, ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DatabaseLayout, DialectCapabilities, InsertBatchLimits, InsertConflict, KeysetDirection,
    LiteralError, Placeholder, SqlDialect,
};
use tablepro_core::export::value_to_text;
use tablepro_core::filter::FilterOp;
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::sql_syntax::{ExpressionSyntaxError, HistoryRecording, SqlGrammar, TypeSyntaxError};
use tablepro_core::value::Value;

/// SurrealDB speaks SurrealQL. A table's page, count, export and saves are
/// written as SurrealQL by `tablepro_core::document`, which the builders
/// hand a table to on seeing this grammar, so the row-window and row-id
/// fragments below are never reached. Names, literals and placeholders are
/// SurrealQL text, so a copy or an export runs again.
#[derive(Debug, Default, Clone, Copy)]
pub struct SurrealDialect;

impl SqlDialect for SurrealDialect {
    fn database_layout(&self) -> DatabaseLayout {
        DatabaseLayout::AsSchemas
    }

    /// A SurrealDB write reports the records it changed, and a record id is
    /// unique, so a save can prove it touched the record it meant to, and a
    /// `CREATE` with an id already taken fails rather than overwriting.
    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            exact_row_counts: true,
            insert_conflict: InsertConflict::Refused,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        // The `Surreal` variant and its `sql_syntax::surreal` module are a
        // core addition this driver depends on (see docs/drivers/surrealdb.md).
        SqlGrammar::Surreal
    }

    fn quote_identifier(&self, name: &str) -> String {
        // SurrealQL quotes an identifier with backticks; a backtick or a
        // backslash inside is escaped.
        let escaped = name.replace('\\', "\\\\").replace('`', "\\`");
        format!("`{escaped}`")
    }

    fn placeholder(&self, ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        let column = match target {
            BindTarget::Column(column) => Some(column),
            BindTarget::Pattern | BindTarget::EngineRowId(_) => None,
        };
        let param = tablepro_core::document::bind_param(value, column, None)?;
        // SurrealDB binds by name; the driver fills a `$p<n>` variable per
        // ordinal from the bound params.
        Ok(Placeholder::bound(format!("$p{ordinal}"), param))
    }

    /// A value as SurrealQL text, for Copy As and an export of statements.
    fn literal(&self, value: &Value, _column: &ColumnType) -> Result<String, LiteralError> {
        Ok(match value {
            Value::Null => "NULL".to_owned(),
            Value::Bool(flag) => flag.to_string(),
            Value::Int32(number) => number.to_string(),
            Value::Int(number) => number.to_string(),
            Value::UInt(number) => number.to_string(),
            Value::Float32(number) => number.to_string(),
            Value::Float64(number) => number.to_string(),
            Value::Text(text) => single_quoted(text),
            Value::Json(json) => json.as_str().to_owned(),
            other => match value_to_text(other) {
                Some(text) => single_quoted(&text),
                None => {
                    return Err(LiteralError::Unrepresentable {
                        found: other.variant_name(),
                    });
                }
            },
        })
    }

    fn escape_like_text(&self, text: &str) -> String {
        text.to_owned()
    }

    fn filter_operators(&self, column: &ColumnInfo) -> &'static [FilterOp] {
        tablepro_core::filter::operators_for(&column.column_type.kind)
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

    /// A field's type is each record's own, so no type is written.
    fn parse_type(&self, _text: &str) -> Result<ColumnType, TypeSyntaxError> {
        Err(TypeSyntaxError::Invalid)
    }

    fn parse_expression(&self, _text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        Err(ExpressionSyntaxError::Invalid)
    }

    fn history_recording(&self, sql: &str) -> HistoryRecording {
        tablepro_core::sql_syntax::surreal::history_recording(sql)
    }

    /// A record a step: a `CREATE` that fails keeps the records before it,
    /// which one step's outcome cannot say, so an import names exactly the
    /// rows that did not land.
    fn insert_batch_limits(&self) -> InsertBatchLimits {
        InsertBatchLimits {
            rows: 1,
            ..InsertBatchLimits::DEFAULT
        }
    }

    fn insert_default_row(&self, _table_sql: &str) -> Option<String> {
        None
    }

    /// A field given back to the server is removed with `UNSET`, as a new
    /// record leaves it out.
    fn update_sets_default(&self) -> bool {
        true
    }

    fn reads_missing_as_null(&self) -> bool {
        true
    }
}

/// A SurrealQL single-quoted string, doubling an inner quote.
fn single_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_backtick_quoted_and_a_quote_inside_is_escaped() {
        assert_eq!(SurrealDialect.quote_identifier("person"), "`person`");
        assert_eq!(SurrealDialect.quote_identifier("a`b"), "`a\\`b`");
    }

    #[test]
    fn a_value_renders_as_surrealql() {
        let literal = |value: Value| {
            SurrealDialect
                .literal(&value, &ColumnType::unknown())
                .expect("a literal")
        };
        assert_eq!(literal(Value::Int(7)), "7");
        assert_eq!(literal(Value::Text("it's".to_owned())), "'it''s'");
        assert_eq!(literal(Value::Null), "NULL");
    }

    #[test]
    fn a_record_a_step_and_missing_fields_read_as_null() {
        assert_eq!(SurrealDialect.insert_batch_limits().rows, 1);
        assert!(SurrealDialect.update_sets_default());
        assert!(SurrealDialect.reads_missing_as_null());
    }
}
