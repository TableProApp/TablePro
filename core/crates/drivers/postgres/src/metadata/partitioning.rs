use tablepro_core::DriverError;
use tablepro_core::ddl::TablePartitioning;
use tablepro_core::meta::TableRef;
use tokio_postgres::Client;

use super::{decode_error, text_rows};

/// The table's own partition key, and the parent and bound of one that is
/// a partition itself. A table can have both.
pub(super) const PARTITIONING_SQL: &str = "\
SELECT CASE WHEN c.relkind = 'p' THEN pg_catalog.pg_get_partkeydef(c.oid)::text END,
       CASE WHEN c.relispartition THEN pg_catalog.pg_get_expr(c.relpartbound, c.oid)::text END,
       n.nspname::text,
       p.relname::text
FROM pg_catalog.pg_class c
LEFT JOIN pg_catalog.pg_inherits i ON i.inhrelid = c.oid AND c.relispartition
LEFT JOIN pg_catalog.pg_class p ON p.oid = i.inhparent
LEFT JOIN pg_catalog.pg_namespace n ON n.oid = p.relnamespace
WHERE c.oid = $1::text::oid AND (c.relkind = 'p' OR c.relispartition)";

pub(super) async fn fetch_partitioning(
    client: &Client,
    relation: &str,
) -> Result<Option<TablePartitioning>, DriverError> {
    let field = decode_error("pg_class");
    let rows = text_rows(client, PARTITIONING_SQL, &[relation]).await?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let scheme: Option<String> = row.try_get(0).map_err(&field)?;
    let bound: Option<String> = row.try_get(1).map_err(&field)?;
    let schema: Option<String> = row.try_get(2).map_err(&field)?;
    let parent: Option<String> = row.try_get(3).map_err(&field)?;
    Ok(match (bound, parent) {
        (Some(bound), Some(parent)) => Some(TablePartitioning::Partition {
            parent: TableRef::new(schema, parent),
            bound,
            scheme,
        }),
        _ => scheme.map(|scheme| TablePartitioning::Parent { scheme }),
    })
}
