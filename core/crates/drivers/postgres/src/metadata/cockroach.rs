//! What CockroachDB answers only through its own SHOW statements.

use tablepro_core::DriverError;
use tablepro_core::ddl::TableSource;
use tablepro_core::meta::{RowCountEstimate, TableEstimate};
use tokio_postgres::Client;

use super::{decode_error, text_rows};

/// The table's quoted name, since SHOW takes no OID. A plain view stores
/// nothing, so it has no row.
pub(super) const TABLE_NAME_SQL: &str = "\
SELECT pg_catalog.quote_ident(n.nspname::text) || '.' || pg_catalog.quote_ident(c.relname::text)
FROM pg_catalog.pg_class c
JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
WHERE c.oid = $1::text::oid AND c.relkind IN ('r', 'm')";

async fn table_name(client: &Client, relation: &str) -> Result<Option<String>, DriverError> {
    text_rows(client, TABLE_NAME_SQL, &[relation])
        .await?
        .first()
        .map(|row| row.try_get(0).map_err(decode_error("pg_class")))
        .transpose()
}

/// The row count of the newest full statistics, which the planner reads
/// too. `pg_class.reltuples` is NULL here. A partial collection counts
/// only the rows it looked at.
fn row_count_sql(table: &str) -> String {
    format!(
        "SELECT row_count::int8 FROM [SHOW STATISTICS FOR TABLE {table}] \
         WHERE COALESCE(partial_predicate, '') = '' ORDER BY created DESC LIMIT 1"
    )
}

pub(super) async fn table_estimate(client: &Client, relation: &str) -> Result<TableEstimate, DriverError> {
    let mut rows = RowCountEstimate::Unknown;
    if let Some(table) = table_name(client, relation).await?
        && let Some(row) = text_rows(client, &row_count_sql(&table), &[]).await?.first()
    {
        let count: i64 = row.try_get(0).map_err(decode_error("table_statistics"))?;
        rows = u64::try_from(count).map_or(RowCountEstimate::Unknown, RowCountEstimate::Approximate);
    }
    // There is no heap to page through by address.
    Ok(TableEstimate {
        rows,
        heap_blocks: None,
    })
}

/// The server's own CREATE TABLE, with the table's indexes, foreign keys
/// and comments. One written from the catalog would turn the hidden
/// columns of a hash index into columns of the table.
pub(super) async fn table_source(client: &Client, relation: &str) -> Result<Option<TableSource>, DriverError> {
    let Some(table) = table_name(client, relation).await? else {
        return Ok(None);
    };
    let sql = format!("SELECT create_statement FROM [SHOW CREATE {table}]");
    let rows = text_rows(client, &sql, &[]).await?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let statement: String = row.try_get(0).map_err(decode_error("create_statement"))?;
    Ok(Some(TableSource {
        create_statement: statement.trim_end().trim_end_matches(';').to_owned(),
        dependents: Vec::new(),
    }))
}
