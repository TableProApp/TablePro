//! What CockroachDB answers only through its own SHOW statements.

use std::collections::HashMap;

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

/// 25.4 has no function that measures a table, and the later ones answer
/// NULL.
pub(super) const COMMENT_SQL: &str = "\
SELECT pg_catalog.obj_description(c.oid, 'pg_class')
FROM pg_catalog.pg_class c
WHERE c.oid = $1::text::oid";

pub(super) async fn table_comment(client: &Client, relation: &str) -> Result<Option<String>, DriverError> {
    let rows = text_rows(client, COMMENT_SQL, &[relation]).await?;
    match rows.first() {
        Some(row) => row.try_get(0).map_err(decode_error("pg_class")),
        None => Ok(None),
    }
}

/// An admin has every privilege on every table.
pub(crate) async fn cockroach_login_is_admin(client: &Client) -> Result<bool, DriverError> {
    let sql = "SELECT pg_catalog.pg_has_role(current_user, 'admin', 'MEMBER')";
    let rows = text_rows(client, sql, &[]).await?;
    rows.first()
        .map_or(Ok(false), |row| row.try_get(0).map_err(decode_error("pg_roles")))
}

/// A key to a table the login can't see has no table to join.
const HIDES_PARTS_SQL: &str = "\
SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint c
                WHERE c.conrelid = $1::text::oid AND c.contype = 'f'
                  AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_class t WHERE t.oid = c.confrelid))";

pub(crate) async fn cockroach_hides_parts_of(client: &Client, relation: &str) -> Result<bool, DriverError> {
    let rows = text_rows(client, HIDES_PARTS_SQL, &[relation]).await?;
    rows.first()
        .map_or(Ok(false), |row| row.try_get(0).map_err(decode_error("pg_constraint")))
}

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

/// The statements that make the table's indexes, by name, but for those a
/// key makes. `pg_get_indexdef` prints clauses here that the server does
/// not take back.
pub(super) async fn index_statements(client: &Client, relation: &str) -> Result<HashMap<String, String>, DriverError> {
    let Some(table) = table_name(client, relation).await? else {
        return Ok(HashMap::new());
    };
    let sql = format!(
        "SELECT s.index_name, s.create_statement FROM [SHOW CREATE INDEXES FROM {table}] s \
         WHERE NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint c \
         WHERE c.conrelid = $1::text::oid AND c.conname = s.index_name AND c.contype IN ('p', 'u'))"
    );
    let field = decode_error("create_statement");
    text_rows(client, &sql, &[relation])
        .await?
        .iter()
        .map(|row| Ok((row.try_get(0).map_err(&field)?, row.try_get(1).map_err(&field)?)))
        .collect()
}

/// 25.4 has no `pg_get_triggerdef`.
pub(super) fn trigger_sql(schema: &str, name: &str, table: &str) -> String {
    let quoted = |name: &str| format!("\"{}\"", name.replace('"', "\"\""));
    format!(
        "SELECT create_statement FROM [SHOW CREATE TRIGGER {} ON {}.{}]",
        quoted(name),
        quoted(schema),
        quoted(table)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_end_the_statement_that_shows_a_trigger() {
        assert_eq!(
            trigger_sql("public", "a\"b", "T b"),
            "SELECT create_statement FROM [SHOW CREATE TRIGGER \"a\"\"b\" ON \"public\".\"T b\"]"
        );
    }
}
