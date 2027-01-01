// The key digest and the sync digest (0054, Integrity): SHA-256 over tables in a fixed order, each framed as
// `LP(name) || u32(row count)` and then its rows in the byte order of their encoded primary keys. A row is its values
// in column order, the primary key first, which is how the file stores it: the encoded key, then the other columns.

use sha2::{Digest, Sha256};
use sqlx::{AssertSqlSafe, Sqlite, Transaction};

use super::super::codec;
use super::super::file::{SCHEMA_VERSION, plain_name, sql};
use crate::api::error::StateError;
use crate::api::state::{Provider, Row, Table};

// A table's rows as the file stores them: the encoded primary key and the other columns, in key order.
pub(crate) type Stored = Vec<(Vec<u8>, Vec<u8>)>;

// iCloud files have no key tables, so their key digest covers none.
pub(crate) const fn key_tables(provider: Provider) -> &'static [Table] {
    match provider {
        Provider::Service => &Table::KEY,
        Provider::ICloud => &[],
    }
}

// The tables a format after 2 added. The digests take them after the others in name order, with the tables of a newer
// format this build does not know, so an older build that opens a newer format sums its file the way it was sealed
// (0105).
const ADDED_AFTER_FORMAT_2: [Table; 8] = [
    Table::ZoneDeletions,
    Table::SealedFloors,
    Table::SealedIds,
    Table::SealedMarks,
    Table::TeamScopes,
    Table::TeamJoins,
    Table::VaultRequests,
    Table::ComparedNames,
];

fn frame(hasher: &mut Sha256, table: Table, rows: &Stored) {
    frame_named(hasher, table.name(), rows);
}

fn frame_named(hasher: &mut Sha256, name: &str, rows: &Stored) {
    let name = name.as_bytes();
    hasher.update(u32::try_from(name.len()).unwrap_or(u32::MAX).to_be_bytes());
    hasher.update(name);
    hasher.update(u32::try_from(rows.len()).unwrap_or(u32::MAX).to_be_bytes());
    for (key, columns) in rows {
        hasher.update(key);
        hasher.update(columns);
    }
}

// The binding goes in without its state MAC, since that MAC is computed over this digest.
fn digest_columns(row: &Row) -> Vec<u8> {
    match row {
        Row::Binding(binding) => codec::binding_digest_columns(binding),
        row => codec::columns(row),
    }
}

fn of_rows(tables: &[Table], rows: &[Row]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for table in tables {
        let mut stored: Stored = rows
            .iter()
            .filter(|row| row.key().table() == *table)
            .map(|row| (row.key().encoded(), digest_columns(row)))
            .collect();
        stored.sort();
        frame(&mut hasher, *table, &stored);
    }
    hasher.finalize().into()
}

// The key digest of a file holding `rows`; rows of other tables are left out.
pub fn key_digest(provider: Provider, rows: &[Row]) -> [u8; 32] {
    of_rows(key_tables(provider), rows)
}

// The sync digest of a file holding `rows`; rows of key tables are left out.
pub fn sync_digest(rows: &[Row]) -> [u8; 32] {
    of_rows(&Table::SYNC, rows)
}

pub(crate) async fn read_table(tx: &mut Transaction<'static, Sqlite>, table: Table) -> Result<Stored, StateError> {
    read_named(tx, table.name()).await
}

async fn read_named(tx: &mut Transaction<'static, Sqlite>, name: &str) -> Result<Stored, StateError> {
    let statement = format!("SELECT key, columns FROM {name} ORDER BY key");
    sqlx::query_as::<_, (Vec<u8>, Vec<u8>)>(AssertSqlSafe(statement))
        .fetch_all(&mut **tx)
        .await
        .map_err(sql)
}

// The tables of a newer format this build has no name for, which the file's open checked are plain.
async fn unknown_tables(tx: &mut Transaction<'static, Sqlite>) -> Result<Vec<String>, StateError> {
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM sqlite_schema WHERE type = 'table'")
        .fetch_all(&mut **tx)
        .await
        .map_err(sql)?;
    let known = |name: &str| {
        matches!(name, "_sqlx_migrations" | "last_synced")
            || Table::SYNC
                .into_iter()
                .chain(Table::KEY)
                .any(|table| table.name() == name)
    };
    names
        .into_iter()
        .filter(|name| !known(name))
        .map(|name| {
            if plain_name(&name) {
                Ok(name)
            } else {
                Err(StateError::Integrity)
            }
        })
        .collect()
}

pub(crate) async fn key_digest_in(
    tx: &mut Transaction<'static, Sqlite>,
    provider: Provider,
) -> Result<[u8; 32], StateError> {
    let mut hasher = Sha256::new();
    for table in key_tables(provider) {
        let rows = read_table(tx, *table).await?;
        frame(&mut hasher, *table, &rows);
    }
    Ok(hasher.finalize().into())
}

// The sync tables a schema's digest takes, in order. Schema 1 had no `stores_kinds`, `refused`, `moves` or
// `left_behind` (0066 and 0073, The state file), schema 2 no `zone_deletions` (0086), schema 3 none of the sealed
// tables (0114), schema 5 no `team_scopes` (0152), schema 6 no `team_joins` (0108), schema 7 no
// `vault_requests` (0163), and schema 8 no `compared_names` (0160).
fn sync_tables(schema: u32) -> impl Iterator<Item = Table> {
    Table::SYNC.into_iter().filter(move |table| match table {
        Table::StoresKinds | Table::Refused | Table::Moves | Table::LeftBehind => schema > 1,
        Table::ZoneDeletions => schema > 2,
        Table::SealedFloors | Table::SealedIds | Table::SealedMarks => schema > 3,
        Table::TeamScopes => schema > 5,
        Table::TeamJoins => schema > 6,
        Table::VaultRequests => schema > 7,
        Table::ComparedNames => schema > 8,
        _ => true,
    })
}

pub(crate) async fn sync_digest_in(tx: &mut Transaction<'static, Sqlite>, schema: u32) -> Result<[u8; 32], StateError> {
    let mut hasher = Sha256::new();
    let mut added: Vec<String> = Vec::new();
    for table in sync_tables(schema.min(SCHEMA_VERSION)) {
        if ADDED_AFTER_FORMAT_2.contains(&table) {
            added.push(table.name().to_owned());
            continue;
        }
        let mut rows = read_table(tx, table).await?;
        if table == Table::Binding {
            for (key, columns) in &mut rows {
                let row = codec::decode(table, key, columns)?;
                *columns = digest_columns(&row);
            }
        }
        frame(&mut hasher, table, &rows);
    }
    if schema > SCHEMA_VERSION {
        added.extend(unknown_tables(tx).await?);
    }
    added.sort();
    for name in added {
        let rows = read_named(tx, &name).await?;
        frame_named(&mut hasher, &name, &rows);
    }
    Ok(hasher.finalize().into())
}
