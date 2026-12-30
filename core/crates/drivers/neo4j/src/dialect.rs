use tablepro_core::column::{ColumnInfo, ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DatabaseLayout, DialectCapabilities, InsertConflict, KeysetDirection, LiteralError,
    Placeholder, SqlDialect,
};
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::sql_syntax::{ExpressionSyntaxError, HistoryRecording, SqlGrammar, TypeSyntaxError, WithholdReason};
use tablepro_core::value::Value;

/// Neo4j speaks Cypher. The catalog, a label's page, filters and saves are
/// Cypher the driver builds, so the SQL fragments below are never reached.
/// Names are backtick-quoted and a bound value is a `$`-parameter, so a
/// copy or an export runs again.
#[derive(Debug, Default, Clone, Copy)]
pub struct CypherDialect;

impl SqlDialect for CypherDialect {
    fn database_layout(&self) -> DatabaseLayout {
        // A Neo4j database holds labels the way a schema holds tables.
        DatabaseLayout::AsSchemas
    }

    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            // A Cypher write reports the nodes and relationships it touched.
            exact_row_counts: true,
            // MERGE is how a save avoids a duplicate; a plain CREATE never
            // refuses one.
            insert_conflict: InsertConflict::Refused,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        // Prerequisite: the core has no Cypher grammar. `SqlGrammar::Cypher`
        // with a `sql_syntax::cypher` module (splitter, read/write
        // classifier, credential scanner) has to land before this builds.
        SqlGrammar::Cypher
    }

    fn quote_identifier(&self, name: &str) -> String {
        // Cypher quotes with backticks and doubles an inner backtick.
        format!("`{}`", name.replace('`', "``"))
    }

    fn placeholder(&self, ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        let column = match target {
            BindTarget::Column(column) => Some(column),
            BindTarget::Pattern | BindTarget::EngineRowId(_) => None,
        };
        let param = tablepro_core::document::bind_param(value, column, None)?;
        Ok(Placeholder::bound(format!("$p{}", ordinal + 1), param))
    }

    fn literal(&self, value: &Value, column: &ColumnType) -> Result<String, LiteralError> {
        tablepro_core::document::shell_literal(value, column)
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

    fn parse_type(&self, _text: &str) -> Result<ColumnType, TypeSyntaxError> {
        // A property's type is each node's own, so no type is written.
        Err(TypeSyntaxError::Invalid)
    }

    fn parse_expression(&self, _text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        Err(ExpressionSyntaxError::Invalid)
    }

    fn history_recording(&self, cypher: &str) -> HistoryRecording {
        // Until `sql_syntax::cypher` owns this, a conservative scan keeps a
        // password-bearing statement out of the on-disk history.
        if carries_password(cypher) {
            HistoryRecording::Withhold(WithholdReason::CredentialStatement)
        } else {
            HistoryRecording::Record
        }
    }

    fn update_sets_default(&self) -> bool {
        true
    }

    fn reads_missing_as_null(&self) -> bool {
        true
    }
}

/// The administration statements and procedures that set a password. The
/// core's grammar module is the right home for this; it lives here so the
/// driver never writes one to the history before that lands.
fn carries_password(cypher: &str) -> bool {
    let lower = cypher.to_ascii_lowercase();
    lower.contains("set password")
        || lower.contains("set plaintext password")
        || lower.contains("set encrypted password")
        || lower.contains("dbms.security.createuser")
        || lower.contains("dbms.security.changepassword")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_backtick_quoted() {
        assert_eq!(CypherDialect.quote_identifier("Person"), "`Person`");
        assert_eq!(CypherDialect.quote_identifier("we`ird"), "`we``ird`");
    }

    #[test]
    fn a_value_binds_by_a_named_parameter() {
        let placeholder = CypherDialect
            .placeholder(0, Value::Int(7), BindTarget::Pattern)
            .expect("a parameter");

        assert_eq!(placeholder.sql, "$p1");
    }

    #[test]
    fn the_history_withholds_a_password() {
        assert_eq!(
            CypherDialect.history_recording("ALTER CURRENT USER SET PASSWORD FROM 'a' TO 'b'"),
            HistoryRecording::Withhold(WithholdReason::CredentialStatement)
        );
        assert_eq!(
            CypherDialect.history_recording("CREATE USER alice SET PASSWORD 'secret'"),
            HistoryRecording::Withhold(WithholdReason::CredentialStatement)
        );
        assert_eq!(
            CypherDialect.history_recording("MATCH (n:Person) RETURN n LIMIT 25"),
            HistoryRecording::Record
        );
    }
}
