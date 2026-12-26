use crate::column::{ColumnInfo, ResultColumn};
use crate::dialect::SqlDialect;
use crate::dml::KeyComponent;

const ALIAS_PREFIX: &str = "__tablepro_key_";

/// A key column whose cell does not say which value the row holds, with
/// the expression that reads that value (`SqlDialect::exact_key`).
pub(super) struct ExactKey {
    pub(super) column: usize,
    pub(super) name: String,
    pub(super) projection: String,
}

/// The exact keys a page of `columns` reads. The apps name a saved row by
/// the columns flagged `primary_key`, which can hold more than the
/// identity does: a ClickHouse table's partition columns, for one.
pub(super) fn exact_keys(
    dialect: &dyn SqlDialect,
    columns: &[ColumnInfo],
    components: &[KeyComponent<'_>],
) -> Vec<ExactKey> {
    columns
        .iter()
        .enumerate()
        .filter(|(_, column)| {
            column.primary_key
                || components
                    .iter()
                    .any(|component| matches!(component, KeyComponent::Column(key) if key.name == column.name))
        })
        .filter_map(|(index, column)| {
            let expression = dialect.exact_key(column)?;
            let name = dialect.quote_identifier(&alias(index));
            Some(ExactKey {
                column: index,
                projection: format!("{expression} AS {name}"),
                name,
            })
        })
        .collect()
}

/// Where a page read the exact value of the key column at `column`, among
/// the hidden columns after its `visible` ones. `None` when the column's
/// own cell names the row, as every cell of a query's result does.
pub fn exact_key_position(read: &[ResultColumn], visible: usize, column: usize) -> Option<usize> {
    let alias = alias(column);
    read.iter()
        .enumerate()
        .skip(visible)
        .find(|(_, read)| read.name == alias)
        .map(|(position, _)| position)
}

fn alias(column: usize) -> String {
    format!("{ALIAS_PREFIX}{column}")
}
