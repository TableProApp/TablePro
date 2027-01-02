use crate::column::ColumnInfo;
use crate::dialect::SqlDialect;
use crate::meta::{RowIdentity, TableRef};
use crate::statement::{Statement, StatementBuilder};
use crate::value::Value;

use super::predicate::key_predicate;
use super::{BuildSqlError, key_components};

pub fn build_delete(
    dialect: &dyn SqlDialect,
    table: &TableRef,
    columns: &[ColumnInfo],
    identity: &RowIdentity,
    key: &[Value],
) -> Result<Statement, BuildSqlError> {
    if crate::document::speaks_shell(dialect) {
        return crate::document::delete(table, columns, identity, key);
    }
    build_delete_with(
        StatementBuilder::for_dialect(dialect),
        dialect,
        table,
        columns,
        identity,
        key,
    )
}

// The same build with a chosen builder, so a save can build the text it sends (inlined) and the text it records
// (bound) from one path.
pub(crate) fn build_delete_with(
    mut builder: StatementBuilder,
    dialect: &dyn SqlDialect,
    table: &TableRef,
    columns: &[ColumnInfo],
    identity: &RowIdentity,
    key: &[Value],
) -> Result<Statement, BuildSqlError> {
    let components = key_components(identity, columns)?;
    let predicate = key_predicate(&mut builder, dialect, &components, key)?;
    builder.push_sql(&dialect.delete_statement(&dialect.qualify(table), &predicate));
    Ok(builder.finish())
}
