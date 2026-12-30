use tablepro_core::column::{ColumnType, SqlExpression};
use tablepro_core::dialect::{
    BindError, BindTarget, DatabaseLayout, DialectCapabilities, InsertConflict, KeysetDirection, LiteralError,
    Placeholder, SqlDialect,
};
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::sql_syntax::{ExpressionSyntaxError, HistoryRecording, SqlGrammar, TypeSyntaxError, WithholdReason};
use tablepro_core::value::Value;

use crate::command::{self, Lexed};

/// etcd has no SQL. The connection still hands out a dialect, because the
/// editor reads its grammar and its history check from one, and every SQL
/// builder refuses: the app never pages, filters or saves rows of a
/// key-value engine through them.
#[derive(Debug, Default, Clone, Copy)]
pub struct EtcdDialect;

impl SqlDialect for EtcdDialect {
    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            exact_row_counts: true,
            insert_conflict: InsertConflict::Refused,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        SqlGrammar::Etcd
    }

    // One flat keyspace, with no databases or schemas.
    fn database_layout(&self) -> DatabaseLayout {
        DatabaseLayout::Single
    }

    /// A key's name as one command argument: as it is where it reads back
    /// whole, quoted otherwise.
    fn quote_identifier(&self, name: &str) -> String {
        let bare = !name.is_empty()
            && !name.starts_with('"')
            && !name.chars().any(|c| c.is_whitespace() || c.is_control());
        if bare {
            return name.to_owned();
        }
        crate::key_name::quoted_argument(name.as_bytes())
    }

    fn placeholder(&self, _ordinal: usize, value: Value, _target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        Err(BindError::Unrepresentable {
            expected: "an etcd command argument",
            found: value.variant_name(),
        })
    }

    fn literal(&self, value: &Value, _column: &ColumnType) -> Result<String, LiteralError> {
        Err(LiteralError::Unrepresentable {
            found: value.variant_name(),
        })
    }

    fn escape_like_text(&self, text: &str) -> String {
        tablepro_core::keyspace::glob_escape(text)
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
        Err(TypeSyntaxError::Invalid)
    }

    fn parse_expression(&self, _text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        Err(ExpressionSyntaxError::Invalid)
    }

    /// A line that sets a password stays out of the history; a line whose
    /// quotes do not close is withheld too, since what is in it is a guess.
    fn history_recording(&self, sql: &str) -> HistoryRecording {
        let mut recording = HistoryRecording::Record;
        for lexed in command::split_commands(sql) {
            match lexed {
                Lexed::Invalid => return HistoryRecording::Withhold(WithholdReason::Untokenizable),
                Lexed::Command(command) if command::carries_credential(&command) => {
                    recording = HistoryRecording::Withhold(WithholdReason::CredentialStatement);
                }
                Lexed::Command(_) => {}
            }
        }
        recording
    }

    fn insert_default_row(&self, _table_sql: &str) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_quoted_only_where_it_would_not_read_back() {
        let dialect = EtcdDialect;

        assert_eq!(dialect.quote_identifier("/registry/pods"), "/registry/pods");
        assert_eq!(dialect.quote_identifier("a key"), r#""a key""#);
        assert_eq!(dialect.quote_identifier(""), r#""""#);
    }

    #[test]
    fn nothing_is_bound_or_parsed_as_sql() {
        let dialect = EtcdDialect;

        assert!(dialect.literal(&Value::Int(1), &ColumnType::unknown()).is_err());
        assert!(dialect.parse_type("integer").is_err());
        assert!(dialect.parse_expression("1 + 1").is_err());
        assert_eq!(dialect.grammar(), SqlGrammar::Etcd);
        assert_eq!(dialect.database_layout(), DatabaseLayout::Single);
    }

    #[test]
    fn the_history_withholds_a_password_and_an_unclosed_line() {
        assert_eq!(
            EtcdDialect.history_recording("user add bob --new-user-password=pw"),
            HistoryRecording::Withhold(WithholdReason::CredentialStatement)
        );
        assert_eq!(
            EtcdDialect.history_recording(r#"get "open"#),
            HistoryRecording::Withhold(WithholdReason::Untokenizable)
        );
        assert_eq!(EtcdDialect.history_recording("get /a"), HistoryRecording::Record);
    }
}
