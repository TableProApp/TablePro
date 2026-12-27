use thiserror::Error;

use crate::dialect::{BindError, LiteralError};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AppSqlError {
    #[error(transparent)]
    Bind(#[from] BindError),
    #[error(transparent)]
    Literal(#[from] LiteralError),
    #[error("the engine matches no regular expressions")]
    NoRegularExpressions,
    #[error("the text holds more than one statement")]
    SeveralStatements,
    #[error("the condition ends the statement")]
    ConditionEndsStatement,
}

impl AppSqlError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Bind(_) => "app_sql.bind",
            Self::Literal(_) => "app_sql.literal",
            Self::NoRegularExpressions => "app_sql.no_regular_expressions",
            Self::SeveralStatements => "app_sql.several_statements",
            Self::ConditionEndsStatement => "app_sql.condition_ends_statement",
        }
    }
}

// Why a row change has no statement. `row` is the number the app gave the change.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AppRowRefusal {
    #[error("the server fills in {column}")]
    ServerOwned { row: i64, column: String },
    #[error("the row's key was not read")]
    KeyNotLoaded { row: i64 },
    #[error("nothing tells the row from another")]
    NoIdentity { row: i64 },
    #[error("{column} cannot be compared to find the row")]
    NotComparable { row: i64, column: String },
    #[error("{column} takes no value written as this one is")]
    Unwritable { row: i64, column: String },
    #[error("the engine has no insert that names no value")]
    NoValues { row: i64 },
}
