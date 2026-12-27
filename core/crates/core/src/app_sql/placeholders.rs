use crate::dialect::{BindTarget, SqlDialect};
use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::script::{LexicalSettings, ScriptPlan, ScriptTokenKind};
use crate::statement::{Statement, StatementBuilder};

use super::{AppParameter, AppSqlError};

// One statement with a `?` for each value. One without a value stays as it is, for the server to refuse, and a value
// without a `?` goes nowhere. A statement the engine takes no parameters in has its values written into it.
pub fn fill_placeholders(
    dialect: &dyn SqlDialect,
    sql: &str,
    parameters: &[AppParameter],
) -> Result<Statement, AppSqlError> {
    let mut builder = match dialect.takes_parameters(sql) {
        true => StatementBuilder::new(),
        false => StatementBuilder::inlining(),
    };
    let mut written = 0;
    for (at, parameter) in placeholders(sql, dialect.grammar()).into_iter().zip(parameters) {
        builder.push_sql(sql.get(written..at).unwrap_or_default());
        let (value, column) = parameter.read(dialect);
        match value.is_null() {
            true => builder.push_sql("NULL"),
            false => builder.push_value(dialect, value, BindTarget::Column(&column))?,
        }
        written = at + 1;
        // `?and` is two words, which `:1and` and `5and` are not.
        let next = sql.get(written..).and_then(|rest| rest.chars().next());
        if next.is_some_and(|next| next.is_alphanumeric() || matches!(next, '_' | '$' | '#')) {
            builder.push_sql(" ");
        }
    }
    builder.push_sql(sql.get(written..).unwrap_or_default());
    Ok(builder.finish())
}

// Outside a string, a quoted name and a comment.
fn placeholders(sql: &str, grammar: SqlGrammar) -> Vec<usize> {
    let plan = ScriptPlan::build(sql, grammar, LexicalSettings::default_for(grammar));
    plan.tokens(0..sql.len())
        .filter(|token| token.kind == ScriptTokenKind::Punct && sql.get(token.range.clone()) == Some("?"))
        .map(|token| token.range.start)
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::app_sql::{AppValue, AppValueKind};
    use crate::dialect::TestDialect;
    use crate::value::Value;

    use super::*;

    fn text(text: &str) -> AppParameter {
        AppParameter::untyped(AppValue::Text(text.to_owned()))
    }

    fn said(value: &str, kind: AppValueKind) -> AppParameter {
        AppParameter {
            kind: Some(kind),
            ..text(value)
        }
    }

    fn values(statement: &Statement) -> Vec<&Value> {
        statement.params().iter().map(|param| param.value()).collect()
    }

    #[test]
    fn only_a_placeholder_takes_a_value() {
        let sql = "SELECT '?', q'[it's ?]', \"a?\" -- ?\n FROM t /* ? */ WHERE a = ?and b = ?";
        let dialect = TestDialect::default().parsing_as(SqlGrammar::Oracle);

        let statement = fill_placeholders(&dialect, sql, &[text("x"), text("y")]).unwrap();

        assert_eq!(
            statement.sql(),
            "SELECT '?', q'[it's ?]', \"a?\" -- ?\n FROM t /* ? */ WHERE a = $1 and b = $2"
        );
        assert_eq!(
            values(&statement),
            [&Value::Text("x".to_owned()), &Value::Text("y".to_owned())]
        );
    }

    #[test]
    fn a_placeholder_with_no_value_stays_and_a_null_is_written() {
        let null = AppParameter::untyped(AppValue::Null);

        let statement = fill_placeholders(&TestDialect::default(), "VALUES (?, ?)", &[null]).unwrap();

        assert_eq!(statement.sql(), "VALUES (NULL, ?)");
        assert!(statement.params().is_empty());
    }

    #[test]
    fn text_is_a_number_where_it_reads_as_one_or_was_said_to_be() {
        let parameters = [
            text("12.5"),
            text("007"),
            text("nan"),
            said("12", AppValueKind::Text),
            said("007", AppValueKind::Number),
            said("yes", AppValueKind::Boolean),
        ];

        let statement = fill_placeholders(&TestDialect::default(), "?, ?, ?, ?, ?, ?", &parameters).unwrap();

        let kinds: Vec<&str> = values(&statement).iter().map(|value| value.variant_name()).collect();
        assert_eq!(kinds, ["Decimal", "Text", "Text", "Text", "Decimal", "Bool"]);
    }
}
