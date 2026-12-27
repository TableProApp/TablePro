use std::collections::HashSet;

use super::one_statement::ends_in_line_comment;
use super::{AppFilter, AppSqlError};
use crate::dialect::SqlDialect;
use crate::meta::TableRef;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSort {
    pub column: String,
    pub descending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppBrowse {
    pub table: TableRef,
    pub filter: AppFilter,
    pub sort: Vec<AppSort>,
    // The names the table had when the app read them, or none if it couldn't.
    pub columns: Vec<String>,
    pub limit: u64,
    pub offset: u64,
}

// Every column as the table has it now: a name read earlier may be gone. A page that has to name them does.
pub fn browse_sql(dialect: &dyn SqlDialect, browse: &AppBrowse) -> Result<String, AppSqlError> {
    let table = dialect.qualify(&browse.table);
    let condition = browse.filter.condition(dialect)?;
    let order: Vec<String> = browse
        .sort
        .iter()
        .map(|sort| {
            let direction = if sort.descending { "DESC" } else { "ASC" };
            format!("{} {direction}", dialect.quote_identifier(&sort.column))
        })
        .collect();
    let order = (!order.is_empty()).then(|| order.join(", "));
    if browse.offset > 0
        && browse.columns.is_empty()
        && dialect.later_pages_need_names()
        && let Some(page) = dialect.page_by_row_address(
            &table,
            condition.as_deref(),
            order.as_deref(),
            browse.limit,
            browse.offset,
        )
    {
        return Ok(page);
    }
    let filter = condition
        .map(|condition| format!(" WHERE {condition}"))
        .unwrap_or_default();
    Ok(dialect.page_read(
        &format!("SELECT * FROM {table}{filter}"),
        &quoted_once(dialect, &browse.columns),
        order.as_deref(),
        browse.limit,
        browse.offset,
    ))
}

// A page of a statement the person wrote. None where the engine has to name the columns and nobody knows them.
pub fn window_statement(
    dialect: &dyn SqlDialect,
    statement: &str,
    columns: &[String],
    limit: u64,
    offset: u64,
) -> Option<String> {
    if offset > 0 && columns.is_empty() && dialect.later_pages_need_names() {
        return None;
    }
    let names: Vec<String> = columns.iter().map(|name| dialect.quote_identifier(name)).collect();
    Some(dialect.page_read(&closed(statement, dialect), &names, None, limit, offset))
}

// A comment at the end would take in whatever follows it on the line.
pub(super) fn closed(sql: &str, dialect: &dyn SqlDialect) -> String {
    match sql.contains("--") || ends_in_line_comment(sql, dialect.grammar()) {
        true => format!("{sql}\n"),
        false => sql.to_owned(),
    }
}

fn quoted_once(dialect: &dyn SqlDialect, columns: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    columns
        .iter()
        .filter(|name| seen.insert(name.as_str()))
        .map(|name| dialect.quote_identifier(name))
        .collect()
}
