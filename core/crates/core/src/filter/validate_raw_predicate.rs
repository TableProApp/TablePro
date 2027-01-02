use crate::dialect::SqlDialect;
use crate::sql_syntax::{ExpressionSyntaxError, MAX_EXPRESSION_LEN, parse_expression};

/// Check that SQL the user typed as a filter is exactly one expression.
///
/// The text is spliced into the page query, so `1=1); DELETE FROM t;
/// SELECT (1` would close the WHERE and run a second statement, and a
/// comment would swallow the clauses after it. The engine's own grammar
/// has to read the whole text as one expression with nothing left over.
/// The filter strip checks before saving a fragment, and every builder
/// checks again, so a fragment edited into a saved filter file is refused
/// when it is replayed.
pub fn validate_raw_predicate(dialect: &dyn SqlDialect, text: &str) -> Result<(), ExpressionSyntaxError> {
    if crate::document::speaks_shell(dialect) {
        return crate::document::typed_document(text)
            .map(|_| ())
            .map_err(|_| ExpressionSyntaxError::Invalid);
    }
    if dialect.escapes_plain_strings() && text.contains('\\') {
        return Err(ExpressionSyntaxError::SessionDependentBackslash);
    }
    parse_expression(dialect.grammar(), text, MAX_EXPRESSION_LEN).map(|_| ())
}

#[cfg(test)]
mod tests {
    use crate::dialect::TestDialect;
    use crate::sql_syntax::SqlGrammar;

    use super::*;

    fn validate(text: &str) -> Result<(), ExpressionSyntaxError> {
        validate_raw_predicate(&TestDialect::exact(), text)
    }

    #[test]
    fn a_predicate_that_closes_the_where_is_refused() {
        assert_eq!(
            validate("1=1); DELETE FROM t; SELECT (1"),
            Err(ExpressionSyntaxError::Invalid)
        );
    }

    #[test]
    fn a_trailing_semicolon_is_refused() {
        assert_eq!(validate("a = 1;"), Err(ExpressionSyntaxError::Invalid));
    }

    #[test]
    fn a_batch_separator_is_refused() {
        assert_eq!(validate("1=1 GO"), Err(ExpressionSyntaxError::Invalid));
    }

    #[test]
    fn a_comment_that_would_swallow_the_rest_is_refused() {
        assert_eq!(validate("a = 1 --"), Err(ExpressionSyntaxError::Comment));
    }

    #[test]
    fn a_mysql_hash_comment_is_refused() {
        let mysql = TestDialect::exact().parsing_as(SqlGrammar::MySql);

        assert_eq!(
            validate_raw_predicate(&mysql, "a = 1 # x"),
            Err(ExpressionSyntaxError::Comment)
        );
    }

    #[test]
    fn a_predicate_ends_where_the_engine_itself_ends_it() {
        let validate = |grammar, text| validate_raw_predicate(&TestDialect::exact().parsing_as(grammar), text);
        for (grammar, text) in [
            (SqlGrammar::BigQuery, "a = 1 --1"),
            (SqlGrammar::BigQuery, "a = 1 # one"),
            (SqlGrammar::Snowflake, "a = 1 // one"),
            (SqlGrammar::Snowflake, r"a = '\'"),
            (SqlGrammar::CockroachDb, r"a = b'\'"),
            (SqlGrammar::CloudflareR2Sql, "a = 1 /*! + 1 */"),
            (SqlGrammar::Trino, "a = 1 -- one"),
            (SqlGrammar::Hana, "a = 1 /* one */"),
            (SqlGrammar::StarRocks, "a = 1 --1"),
            (SqlGrammar::StarRocks, r"a = 'it\'s'"),
        ] {
            assert!(validate(grammar, text).is_err(), "{grammar:?} {text}");
        }
        for (grammar, text) in [
            (SqlGrammar::BigQuery, r"a = 'it\'s'"),
            (SqlGrammar::StarRocks, "a = 'it''s'"),
            (SqlGrammar::KingbaseEs, r"a = 'C:\'"),
            (SqlGrammar::Trino, r"a = 'C:\'"),
            (SqlGrammar::CockroachDb, r"a = 'C:\'"),
            (SqlGrammar::CloudflareR2Sql, "(a = 1 OR b IN (2, 3))"),
            (SqlGrammar::Hana, "a LIKE 'x%'"),
        ] {
            assert_eq!(validate(grammar, text), Ok(()), "{grammar:?} {text}");
        }
    }

    #[test]
    fn a_plain_expression_passes() {
        assert_eq!(validate("a OR b"), Ok(()));
        assert_eq!(validate("length(name) > 3"), Ok(()));
    }
}
