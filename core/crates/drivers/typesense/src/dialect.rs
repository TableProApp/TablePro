use tablepro_core::column::{ColumnInfo, ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DatabaseLayout, DialectCapabilities, InsertBatchLimits, InsertConflict, KeysetDirection,
    LiteralError, Placeholder, SqlDialect,
};
use tablepro_core::filter::FilterOp;
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::sql_syntax::{ExpressionSyntaxError, HistoryRecording, SqlGrammar, TypeSyntaxError, WithholdReason};
use tablepro_core::value::Value;

/// Typesense speaks its REST API, not SQL. A collection's page, count,
/// export and saves are the engine's own HTTP calls, written by the
/// core document path on seeing this grammar, so the SQL fragments below
/// (a row window, a keyset comparison, a row address, a type) are never
/// reached. Names and values are JSON, for a Copy As INSERT or an export
/// to run again.
///
/// GAP (core, shared-file): `SqlGrammar::Typesense` and the REST builders
/// behind `tablepro_core::document` for it do not exist yet. Adding a
/// driver cannot wire them from here; the lead adds the variant and the
/// document path on the group branch. Until then this dialect names a
/// grammar that is not defined, which is the one thing that keeps the
/// crate from building. See `core/docs/drivers/typesense.md`.
#[derive(Debug, Default, Clone, Copy)]
pub struct TypesenseDialect;

impl SqlDialect for TypesenseDialect {
    fn database_layout(&self) -> DatabaseLayout {
        DatabaseLayout::AsSchemas
    }

    /// A document write names one document by its `id`, which is unique,
    /// and an insert with an `id` already taken is refused rather than
    /// overwriting.
    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            exact_row_counts: true,
            insert_conflict: InsertConflict::Refused,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        SqlGrammar::Typesense
    }

    /// A field or collection name as a JSON string.
    fn quote_identifier(&self, name: &str) -> String {
        serde_json::to_string(name).unwrap_or_else(|_| format!("{name:?}"))
    }

    fn placeholder(&self, ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        let column = match target {
            BindTarget::Column(column) => Some(column),
            BindTarget::Pattern | BindTarget::EngineRowId(_) => None,
        };
        let param = tablepro_core::document::bind_param(value, column, None)?;
        Ok(Placeholder::bound(format!("${}", ordinal + 1), param))
    }

    /// A value as the JSON a document holds, for Copy As INSERT and an
    /// export of documents.
    fn literal(&self, value: &Value, _column: &ColumnType) -> Result<String, LiteralError> {
        match value {
            Value::Null => Ok("null".to_owned()),
            Value::Bool(flag) => Ok(flag.to_string()),
            Value::Int32(number) => Ok(number.to_string()),
            Value::Int(number) => Ok(number.to_string()),
            Value::UInt(number) => Ok(number.to_string()),
            Value::Float32(number) => Ok(number.to_string()),
            Value::Float64(number) => Ok(number.to_string()),
            Value::Text(text) => {
                serde_json::to_string(text).map_err(|error| LiteralError::Undecodable {
                    reason: error.to_string(),
                })
            }
            Value::Json(json) => Ok(json.as_str().to_owned()),
            other => Err(LiteralError::Unrepresentable {
                found: other.variant_name(),
            }),
        }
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

    /// A field's type is each document's own, so no type is written.
    fn parse_type(&self, _text: &str) -> Result<ColumnType, TypeSyntaxError> {
        Err(TypeSyntaxError::Invalid)
    }

    fn parse_expression(&self, _text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        Err(ExpressionSyntaxError::Invalid)
    }

    /// A request to `/keys` creates or returns an API key, so it never
    /// goes in the history.
    fn history_recording(&self, sql: &str) -> HistoryRecording {
        if targets_keys(sql) {
            return HistoryRecording::Withhold(WithholdReason::CredentialStatement);
        }
        HistoryRecording::Record
    }

    /// A document a step: a write names one `id`, and an import names
    /// exactly the documents that did not land.
    fn insert_batch_limits(&self) -> InsertBatchLimits {
        InsertBatchLimits {
            rows: 1,
            ..InsertBatchLimits::DEFAULT
        }
    }

    fn insert_default_row(&self, _table_sql: &str) -> Option<String> {
        None
    }

    /// A field given back to the server is dropped from the document, as
    /// a new document leaves it out.
    fn update_sets_default(&self) -> bool {
        true
    }

    fn reads_missing_as_null(&self) -> bool {
        true
    }
}

/// Whether a console request's path is the `/keys` endpoint, in any case
/// and with or without a leading verb.
fn targets_keys(request: &str) -> bool {
    request
        .split_whitespace()
        .any(|word| word.trim_start_matches('/').to_ascii_lowercase().starts_with("keys"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_a_json_string() {
        assert_eq!(TypesenseDialect.quote_identifier(r#"a"b"#), r#""a\"b""#);
    }

    #[test]
    fn scalars_write_as_json() {
        let dialect = TypesenseDialect;
        let json = |value: Value| dialect.literal(&value, &ColumnType::unknown()).unwrap();

        assert_eq!(json(Value::Null), "null");
        assert_eq!(json(Value::Bool(true)), "true");
        assert_eq!(json(Value::Int(7)), "7");
        assert_eq!(json(Value::Text("a\"b".to_owned())), r#""a\"b""#);
    }

    #[test]
    fn the_history_withholds_a_key_request() {
        assert_eq!(
            TypesenseDialect.history_recording("POST /keys\n{\"actions\":[\"*\"]}"),
            HistoryRecording::Withhold(WithholdReason::CredentialStatement)
        );
        assert_eq!(
            TypesenseDialect.history_recording("GET /collections"),
            HistoryRecording::Record
        );
    }
}
