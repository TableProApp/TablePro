use thiserror::Error;

use crate::dialect::{BindError, LiteralError};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AppSqlError {
    #[error(transparent)]
    Bind(#[from] BindError),
    #[error(transparent)]
    Literal(#[from] LiteralError),
}

impl AppSqlError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Bind(_) => "app_sql.bind",
            Self::Literal(_) => "app_sql.literal",
        }
    }
}
