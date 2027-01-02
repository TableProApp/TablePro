use chrono::{DateTime, NaiveDate, NaiveDateTime};

use super::AppSqlError;
use super::browse::closed;
use super::one_statement::goes_on_after;
use super::parameter::{AppValueKind, said_text};
use crate::column::{ColumnKind, ColumnType, TemporalZone};
use crate::dialect::{LikeCase, LikeForm, SqlDialect};
use crate::filter::Combinator;
use crate::value::{OffsetTimestamp, Temporal, Value};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppFilter {
    pub combinator: Combinator,
    pub rules: Vec<AppFilterRule>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppFilterRule {
    Column {
        column: String,
        // None for a column nobody could read.
        kind: Option<AppColumnKind>,
        op: AppFilterOp,
        value: String,
        // The upper end of Between. Without one, `value` holds both around a comma.
        second_value: Option<String>,
        ignores_case: bool,
    },
    // What the person wrote as SQL. One that ends the statement is refused.
    Raw(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppColumnKind {
    Text,
    Number,
    Boolean,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppFilterOp {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    IsNull,
    IsNotNull,
    IsEmpty,
    IsNotEmpty,
    Contains,
    NotContains,
    StartsWith,
    EndsWith,
    In,
    NotIn,
    Between,
    Regex,
}

impl AppFilter {
    // A rule still missing its value filters nothing.
    pub(super) fn condition(&self, dialect: &dyn SqlDialect) -> Result<Option<String>, AppSqlError> {
        let mut conditions = Vec::with_capacity(self.rules.len());
        for rule in &self.rules {
            conditions.extend(rule.condition(dialect)?);
        }
        let joiner = match self.combinator {
            Combinator::And => " AND ",
            Combinator::Or => " OR ",
        };
        if conditions.is_empty() {
            return Ok(None);
        }
        let condition = conditions.join(joiner);
        // Together, since a quote one leaves open can close in the next.
        if self.rules.iter().any(|rule| matches!(rule, AppFilterRule::Raw(_))) {
            goes_on_after(&condition, dialect.grammar())?;
        }
        Ok(Some(condition))
    }
}

impl AppFilterRule {
    fn condition(&self, dialect: &dyn SqlDialect) -> Result<Option<String>, AppSqlError> {
        let (column, kind, op, value, second_value, ignores_case) = match self {
            Self::Raw(raw) => {
                let raw = raw.trim();
                return Ok((!raw.is_empty()).then(|| dialect.raw_predicate_sql(&closed(raw, dialect))));
            }
            Self::Column {
                column,
                kind,
                op,
                value,
                second_value,
                ignores_case,
            } => (
                dialect.quote_identifier(column),
                *kind,
                *op,
                value.as_str(),
                second_value.as_deref(),
                *ignores_case,
            ),
        };
        let operand = |text: &str| operand(dialect, text, kind);
        // Case is a matter of text: LOWER of a number or a moment depends on how the session writes one.
        let folds = ignores_case && matches!(kind, None | Some(AppColumnKind::Text));
        let compared = |operands: &[Operand]| match folds && operands.iter().all(|operand| operand.is_text) {
            true => (
                format!("LOWER({column})"),
                operands
                    .iter()
                    .map(|operand| format!("LOWER({})", operand.sql))
                    .collect::<Vec<_>>(),
            ),
            false => (
                column.clone(),
                operands.iter().map(|operand| operand.sql.clone()).collect(),
            ),
        };
        let comparison = |operator: &str| -> Result<String, AppSqlError> {
            Ok(format!("{column} {operator} {}", operand(value)?.sql))
        };
        let equality = |operator: &str| -> Result<String, AppSqlError> {
            let (column, values) = compared(&[operand(value)?]);
            Ok(format!("{column} {operator} {}", values.join("")))
        };
        let like = |before: &str, after: &str, negated: bool| -> Result<String, AppSqlError> {
            let pattern = format!("{before}{}{after}", dialect.escape_like_text(value));
            let form = LikeForm {
                negated,
                case: if ignores_case {
                    LikeCase::Insensitive
                } else {
                    LikeCase::EngineDefault
                },
                escaped: true,
            };
            Ok(dialect.like_predicate(&column, &text_literal(dialect, &pattern)?, form))
        };
        let list = |keyword: &str| -> Result<Option<String>, AppSqlError> {
            let operands = value
                .split(',')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .map(&operand)
                .collect::<Result<Vec<_>, _>>()?;
            if operands.is_empty() {
                return Ok(None);
            }
            let (column, values) = compared(&operands);
            Ok(Some(format!("{column} {keyword} ({})", values.join(", "))))
        };
        let has_empty_text = matches!(kind, None | Some(AppColumnKind::Text)) && !dialect.empty_text_is_null();
        Ok(Some(match op {
            AppFilterOp::Equal => equality("=")?,
            AppFilterOp::NotEqual => equality("<>")?,
            AppFilterOp::Less => comparison("<")?,
            AppFilterOp::LessOrEqual => comparison("<=")?,
            AppFilterOp::Greater => comparison(">")?,
            AppFilterOp::GreaterOrEqual => comparison(">=")?,
            AppFilterOp::IsEmpty if has_empty_text => format!("({column} IS NULL OR {column} = '')"),
            AppFilterOp::IsNotEmpty if has_empty_text => format!("({column} IS NOT NULL AND {column} <> '')"),
            AppFilterOp::IsNull | AppFilterOp::IsEmpty => format!("{column} IS NULL"),
            AppFilterOp::IsNotNull | AppFilterOp::IsNotEmpty => format!("{column} IS NOT NULL"),
            AppFilterOp::Contains => like("%", "%", false)?,
            AppFilterOp::NotContains => like("%", "%", true)?,
            AppFilterOp::StartsWith => like("", "%", false)?,
            AppFilterOp::EndsWith => like("%", "", false)?,
            AppFilterOp::In => return list("IN"),
            AppFilterOp::NotIn => return list("NOT IN"),
            AppFilterOp::Between => {
                let Some((low, high)) = bounds(value, second_value) else {
                    return Ok(None);
                };
                format!("{column} BETWEEN {} AND {}", operand(low)?.sql, operand(high)?.sql)
            }
            AppFilterOp::Regex => dialect
                .regex_predicate(&column, &text_literal(dialect, value)?, ignores_case)
                .ok_or(AppSqlError::NoRegularExpressions)?,
        }))
    }
}

// None while one of them is missing.
fn bounds<'v>(value: &'v str, second_value: Option<&'v str>) -> Option<(&'v str, &'v str)> {
    let (low, high) = match second_value {
        Some(high) => (value, high),
        None => value.split_once(',').map(|(low, high)| (low.trim(), high.trim()))?,
    };
    (!low.is_empty() && !high.is_empty()).then_some((low, high))
}

struct Operand {
    sql: String,
    is_text: bool,
}

// A space around text is part of it, and around anything else it isn't.
fn operand(dialect: &dyn SqlDialect, written: &str, kind: Option<AppColumnKind>) -> Result<Operand, AppSqlError> {
    let text = written.trim();
    if kind != Some(AppColumnKind::Text) && text.eq_ignore_ascii_case("NULL") {
        return Ok(Operand {
            sql: "NULL".to_owned(),
            is_text: false,
        });
    }
    let (value, column) = match kind {
        Some(AppColumnKind::Other) => {
            moment(text).unwrap_or_else(|| said_text(text, Some(AppValueKind::Text), dialect))
        }
        Some(AppColumnKind::Text) => said_text(text, Some(AppValueKind::Text), dialect),
        Some(AppColumnKind::Number) => said_text(text, Some(AppValueKind::Number), dialect),
        Some(AppColumnKind::Boolean) => said_text(text, Some(AppValueKind::Boolean), dialect),
        None => said_text(text, None, dialect),
    };
    let value = match value {
        Value::Text(_) if matches!(kind, None | Some(AppColumnKind::Text)) => Value::Text(written.to_owned()),
        value => value,
    };
    Ok(Operand {
        sql: dialect.literal(&value, &column)?,
        is_text: matches!(value, Value::Text(_)),
    })
}

fn text_literal(dialect: &dyn SqlDialect, text: &str) -> Result<String, AppSqlError> {
    Ok(dialect.literal(&Value::Text(text.to_owned()), &ColumnType::untyped_text(""))?)
}

// A date or a moment in ISO form. Anything else is left for the server to read.
fn moment(text: &str) -> Option<(Value, ColumnType)> {
    let timestamp = |zone| ColumnType {
        kind: ColumnKind::Timestamp {
            zone,
            fractional_digits: None,
        },
        ..ColumnType::untyped_text("")
    };
    if let Ok(date) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        let column = ColumnType {
            kind: ColumnKind::Date,
            ..ColumnType::untyped_text("")
        };
        return Some((Value::Date(Temporal::Finite(date)), column));
    }
    let spaced = text.replacen('T', " ", 1);
    if let Ok(moment) = NaiveDateTime::parse_from_str(&spaced, "%Y-%m-%d %H:%M:%S%.f") {
        return Some((
            Value::Timestamp(Temporal::Finite(moment)),
            timestamp(TemporalZone::Naive),
        ));
    }
    let moment = ["%Y-%m-%d %H:%M:%S%.f%:z", "%Y-%m-%d %H:%M:%S%.f %:z"]
        .iter()
        .find_map(|format| DateTime::parse_from_str(&spaced, format).ok())?;
    let value = Value::TimestampTz(Temporal::Finite(OffsetTimestamp::from_datetime(moment)));
    Some((value, timestamp(TemporalZone::Offset)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialect::TestDialect;
    use crate::sql_syntax::SqlGrammar;

    fn condition(grammar: SqlGrammar, conditions: &[&str]) -> Result<Option<String>, AppSqlError> {
        let filter = AppFilter {
            combinator: Combinator::And,
            rules: conditions
                .iter()
                .map(|sql| AppFilterRule::Raw((*sql).to_owned()))
                .collect(),
        };
        filter.condition(&TestDialect::default().parsing_as(grammar))
    }

    #[test]
    fn a_condition_that_ends_the_statement_is_refused() {
        for (grammar, conditions) in [
            (SqlGrammar::Oracle, &["1 = 1 \u{ff0f}*'*/; DROP TABLE t --'"][..]),
            (SqlGrammar::Oracle, &["1 = 1\n\u{c}/\nDROP TABLE t"]),
            (SqlGrammar::Oracle, &["a = 1;"]),
            (SqlGrammar::Oracle, &["a = '", "' OR 1 = 1); DROP TABLE t --"]),
            (SqlGrammar::PostgreSql, &["a = 1); DROP TABLE t --"]),
            (SqlGrammar::PostgreSql, &["a = 1; DROP TABLE t"]),
            (SqlGrammar::MySql, &["a = 1 # one\n; DROP TABLE t"]),
            (SqlGrammar::StarRocks, &["a = 1; DROP TABLE t"]),
            (SqlGrammar::StarRocks, &["a = 1 #\n; DROP TABLE t"]),
            (SqlGrammar::MsSql, &["a = 1; DROP TABLE t"]),
            (SqlGrammar::MsSql, &["a = 1\nGO\nDROP TABLE t"]),
            (SqlGrammar::Sqlite, &["a = 1;"]),
        ] {
            assert_eq!(
                condition(grammar, conditions),
                Err(AppSqlError::ConditionEndsStatement),
                "{grammar:?} {conditions:?}"
            );
        }
    }

    #[test]
    fn a_condition_keeps_its_comments_and_text() {
        for (grammar, sql, written) in [
            (SqlGrammar::Oracle, "a = ';' -- b; c", "(a = ';' -- b; c\n)"),
            (SqlGrammar::Oracle, "a = 1 \u{ff0d}- one", "(a = 1 \u{ff0d}- one\n)"),
            (SqlGrammar::Oracle, "a\n/ 2 = 1 /* ; */", "(a\n/ 2 = 1 /* ; */)"),
            (SqlGrammar::MySql, "a = 1 # one", "(a = 1 # one\n)"),
        ] {
            assert_eq!(condition(grammar, &[sql]), Ok(Some(written.to_owned())), "{sql:?}");
        }
    }

    // MySQL runs a /*! */ comment, so a ; inside it ends the statement; StarRocks reads it as plain text.
    #[test]
    fn a_bang_comment_is_run_on_mysql_and_plain_on_starrocks() {
        let sql = "a = 1 /*! ; DROP TABLE t */";
        assert_eq!(
            condition(SqlGrammar::MySql, &[sql]),
            Err(AppSqlError::ConditionEndsStatement)
        );
        assert!(matches!(condition(SqlGrammar::StarRocks, &[sql]), Ok(Some(_))));
    }
}
