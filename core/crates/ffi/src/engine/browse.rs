use tablepro_core::app_sql::{
    self, AppBrowse, AppColumnKind, AppFilter, AppFilterOp, AppFilterRule, AppParameter, AppScript, AppSort,
};
use tablepro_core::filter::Combinator;

use super::session::EngineSession;
use super::value::EngineParameter;
use crate::catalog::TableName;
use crate::error::CoreError;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineBrowse {
    pub table: TableName,
    pub rules: Vec<EngineFilterRule>,
    // Whether one rule is enough for a row to show.
    pub any_rule: bool,
    pub sort: Vec<EngineSort>,
    // The table's columns as the app last read them, empty where it couldn't.
    pub columns: Vec<String>,
    pub limit: u64,
    pub offset: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineSort {
    pub column: String,
    pub descending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineFilterRule {
    Column {
        column: String,
        // None for a column whose type nobody knows.
        kind: Option<EngineColumnKind>,
        op: EngineFilterOp,
        value: String,
        // The upper end of Between. Without one, `value` holds both around a comma.
        second_value: Option<String>,
        ignores_case: bool,
    },
    // A condition the person wrote. One that ends the statement is `app_sql.condition_ends_statement`.
    Raw {
        sql: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineColumnKind {
    Text,
    Number,
    Boolean,
    Other,
}

// In and NotIn take their values around commas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineFilterOp {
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

// SQL an app opens in an editor for the person to finish or run.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineScript {
    NewView,
    // For a view whose own text the server did not give.
    ReplaceView { view: TableName },
    NewTrigger { table: TableName },
    TablesOf { schema: String },
}

#[uniffi::export]
impl EngineSession {
    pub fn browse_sql(&self, browse: EngineBrowse) -> Result<String, CoreError> {
        let browse = AppBrowse {
            table: browse.table.into(),
            filter: AppFilter {
                combinator: if browse.any_rule {
                    Combinator::Or
                } else {
                    Combinator::And
                },
                rules: browse.rules.into_iter().map(Into::into).collect(),
            },
            sort: browse
                .sort
                .into_iter()
                .map(|sort| AppSort {
                    column: sort.column,
                    descending: sort.descending,
                })
                .collect(),
            columns: browse.columns,
            limit: browse.limit,
            offset: browse.offset,
        };
        Ok(app_sql::browse_sql(&*self.shared.connection.dialect(), &browse)?)
    }

    // A page of a statement the person wrote, with no `;` at its end. None where the server is too old to page without
    // the names of the columns and `columns` has none.
    pub fn window_statement(&self, statement: String, columns: Vec<String>, limit: u64, offset: u64) -> Option<String> {
        app_sql::window_statement(&*self.shared.connection.dialect(), &statement, &columns, limit, offset)
    }

    // The value as SQL, for a statement the person reads or copies.
    pub fn literal(&self, value: EngineParameter) -> Result<String, CoreError> {
        let value: AppParameter = value.into();
        Ok(value.literal(&*self.shared.connection.dialect())?)
    }

    pub fn quoted(&self, name: String) -> String {
        self.shared.connection.dialect().quote_identifier(&name)
    }

    pub fn script(&self, script: EngineScript) -> Option<String> {
        self.shared.connection.dialect().app_script(&script.into())
    }
}

impl From<EngineScript> for AppScript {
    fn from(script: EngineScript) -> Self {
        match script {
            EngineScript::NewView => Self::NewView,
            EngineScript::ReplaceView { view } => Self::ReplaceView(view.into()),
            EngineScript::NewTrigger { table } => Self::NewTrigger(table.into()),
            EngineScript::TablesOf { schema } => Self::TablesOf { schema },
        }
    }
}

impl From<EngineFilterRule> for AppFilterRule {
    fn from(rule: EngineFilterRule) -> Self {
        match rule {
            EngineFilterRule::Raw { sql } => Self::Raw(sql),
            EngineFilterRule::Column {
                column,
                kind,
                op,
                value,
                second_value,
                ignores_case,
            } => Self::Column {
                column,
                kind: kind.map(Into::into),
                op: op.into(),
                value,
                second_value,
                ignores_case,
            },
        }
    }
}

impl From<EngineColumnKind> for AppColumnKind {
    fn from(kind: EngineColumnKind) -> Self {
        match kind {
            EngineColumnKind::Text => Self::Text,
            EngineColumnKind::Number => Self::Number,
            EngineColumnKind::Boolean => Self::Boolean,
            EngineColumnKind::Other => Self::Other,
        }
    }
}

impl From<EngineFilterOp> for AppFilterOp {
    fn from(op: EngineFilterOp) -> Self {
        match op {
            EngineFilterOp::Equal => Self::Equal,
            EngineFilterOp::NotEqual => Self::NotEqual,
            EngineFilterOp::Less => Self::Less,
            EngineFilterOp::LessOrEqual => Self::LessOrEqual,
            EngineFilterOp::Greater => Self::Greater,
            EngineFilterOp::GreaterOrEqual => Self::GreaterOrEqual,
            EngineFilterOp::IsNull => Self::IsNull,
            EngineFilterOp::IsNotNull => Self::IsNotNull,
            EngineFilterOp::IsEmpty => Self::IsEmpty,
            EngineFilterOp::IsNotEmpty => Self::IsNotEmpty,
            EngineFilterOp::Contains => Self::Contains,
            EngineFilterOp::NotContains => Self::NotContains,
            EngineFilterOp::StartsWith => Self::StartsWith,
            EngineFilterOp::EndsWith => Self::EndsWith,
            EngineFilterOp::In => Self::In,
            EngineFilterOp::NotIn => Self::NotIn,
            EngineFilterOp::Between => Self::Between,
            EngineFilterOp::Regex => Self::Regex,
        }
    }
}
