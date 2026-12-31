use tablepro_core::column::{ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DatabaseLayout, DialectCapabilities, InsertConflict, KeysetDirection, LiteralError,
    Placeholder, SqlDialect,
};
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::sql_syntax::{ExpressionSyntaxError, HistoryRecording, SqlGrammar, TypeSyntaxError, WithholdReason};
use tablepro_core::value::Value;

/// Elasticsearch speaks its Query DSL over REST. An index's page, count,
/// filter, export and saves are written as `_search` and `_bulk` requests
/// by the engine's query layer, which the builders reach on seeing this
/// grammar, so the SQL fragments below (a row window, a keyset, a row
/// address, a type) are never used and write nothing. The editor takes
/// Kibana console input, highlighted as JSON.
///
/// `SqlGrammar::Elasticsearch` and that query layer are additions to
/// `tablepro-core`; see `core/docs/drivers/elasticsearch.md`. The methods
/// here that return nothing are the shape the contract asks a non-SQL
/// dialect to keep, as the MongoDB dialect does.
#[derive(Debug, Default, Clone, Copy)]
pub struct ElasticsearchDialect;

impl SqlDialect for ElasticsearchDialect {
    fn database_layout(&self) -> DatabaseLayout {
        DatabaseLayout::AsSchemas
    }

    /// A single-document write names exactly one document by `_id`, and
    /// indexing a document whose `_id` is taken overwrites it.
    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            exact_row_counts: true,
            insert_conflict: InsertConflict::Replaced,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        SqlGrammar::Elasticsearch
    }

    /// A field or index name. The query layer quotes it for JSON; this is
    /// the plain name for a message.
    fn quote_identifier(&self, name: &str) -> String {
        name.to_owned()
    }

    fn placeholder(&self, ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        let column = match target {
            BindTarget::Column(column) => Some(column),
            BindTarget::Pattern | BindTarget::EngineRowId(_) => None,
        };
        let param = tablepro_core::document::bind_param(value, column, None)?;
        Ok(Placeholder::bound(format!("${}", ordinal + 1), param))
    }

    fn literal(&self, _value: &Value, _column: &ColumnType) -> Result<String, LiteralError> {
        Ok(String::new())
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

    /// A field's type is each document's own, so no type is written.
    fn parse_type(&self, _text: &str) -> Result<ColumnType, TypeSyntaxError> {
        Err(TypeSyntaxError::Invalid)
    }

    fn parse_expression(&self, _text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        Err(ExpressionSyntaxError::Invalid)
    }

    /// A console request to the security API carries a password or an API
    /// key, so it is kept out of the history.
    fn history_recording(&self, sql: &str) -> HistoryRecording {
        if carries_credentials(sql) {
            return HistoryRecording::Withhold(WithholdReason::CredentialStatement);
        }
        HistoryRecording::Record
    }

    /// A missing field reads as null.
    fn reads_missing_as_null(&self) -> bool {
        true
    }
}

/// Whether a console request would store a secret: the security API's user,
/// role-mapping and API-key endpoints, or any body that names a password
/// or key.
fn carries_credentials(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("_security") || lower.contains("\"password\"") || lower.contains("\"api_key\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_history_withholds_a_credential_request() {
        assert_eq!(
            ElasticsearchDialect.history_recording("POST /_security/user/ann\n{\"password\": \"s3cret\"}"),
            HistoryRecording::Withhold(WithholdReason::CredentialStatement)
        );
        assert_eq!(
            ElasticsearchDialect.history_recording("GET /books/_search\n{\"query\": {\"match_all\": {}}}"),
            HistoryRecording::Record
        );
    }

    #[test]
    fn nothing_is_written_as_sql() {
        let dialect = ElasticsearchDialect;

        assert_eq!(dialect.grammar(), SqlGrammar::Elasticsearch);
        assert_eq!(dialect.row_window(None, 10, 0), "");
        assert!(dialect.parse_type("keyword").is_err());
        assert!(dialect.reads_missing_as_null());
    }
}
