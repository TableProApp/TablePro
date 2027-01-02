use crate::column::ColumnInfo;
use crate::dialect::SqlDialect;
use crate::filter::{FilterSet, build_filter};
use crate::meta::TableRef;
use crate::statement::{Statement, StatementBuilder};

use super::BrowseSqlError;
use super::select_parts::where_clause;

/// The count the paginator shows, under the same filter as the page.
///
/// The count expression is the dialect's, because COUNT(*) is a 32-bit
/// int on SQL Server and fails past two billion rows.
pub fn build_count(
    dialect: &dyn SqlDialect,
    table: &TableRef,
    columns: &[ColumnInfo],
    filter: &FilterSet,
) -> Result<Statement, BrowseSqlError> {
    if crate::document::speaks_shell(dialect) {
        return crate::document::count(table, columns, filter);
    }
    let mut builder = StatementBuilder::for_dialect(dialect);
    let mut conditions = Vec::new();
    if build_filter(&mut builder, dialect, columns, filter)? {
        conditions.push(builder.take_fragment());
    }
    let suffix = match conditions.is_empty() {
        true => "",
        false => dialect.filtered_read_suffix(),
    };
    builder.push_sql(&format!(
        "SELECT {} FROM {}{}{suffix}",
        dialect.count_all(),
        dialect.qualify(table),
        where_clause(&conditions)
    ));
    Ok(builder.finish())
}
