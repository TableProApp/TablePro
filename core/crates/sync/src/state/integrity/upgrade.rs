// A file an older schema wrote (0054, The sync digest: each row's columns in the order the file's schema version
// defines). Its rows take this schema's encoding in the open's transaction, and the open's commit seals them, so no
// commit leaves the file under one schema's digest with the other's rows.

use sqlx::{AssertSqlSafe, Sqlite, Transaction};

use super::super::codec;
use super::super::file::{SCHEMA_VERSION, read, sql, write};
use super::digest;
use crate::api::error::StateError;
use crate::api::state::{Row, RowKey, Table};

// Whether the file was in another schema and now holds this schema's rows. Each call after the first finds nothing to
// do.
pub(super) async fn rows(tx: &mut Transaction<'static, Sqlite>) -> Result<bool, StateError> {
    let Some(Row::Binding(mut binding)) = read(tx, &RowKey::Binding).await? else {
        return Err(StateError::Integrity);
    };
    let added: &[Table] = match binding.schema_version {
        SCHEMA_VERSION => return Ok(false),
        1 => &[
            Table::StoresKinds,
            Table::Refused,
            Table::Moves,
            Table::LeftBehind,
            Table::ZoneDeletions,
            Table::SealedFloors,
            Table::SealedIds,
            Table::SealedMarks,
            Table::TeamScopes,
            Table::TeamJoins,
            Table::VaultRequests,
            Table::ComparedNames,
        ],
        2 => &[
            Table::ZoneDeletions,
            Table::SealedFloors,
            Table::SealedIds,
            Table::SealedMarks,
            Table::TeamScopes,
            Table::TeamJoins,
            Table::VaultRequests,
            Table::ComparedNames,
        ],
        3 => &[
            Table::SealedFloors,
            Table::SealedIds,
            Table::SealedMarks,
            Table::TeamScopes,
            Table::TeamJoins,
            Table::VaultRequests,
            Table::ComparedNames,
        ],
        4 | 5 => &[
            Table::TeamScopes,
            Table::TeamJoins,
            Table::VaultRequests,
            Table::ComparedNames,
        ],
        6 => &[Table::TeamJoins, Table::VaultRequests, Table::ComparedNames],
        7 => &[Table::VaultRequests, Table::ComparedNames],
        8 => &[Table::ComparedNames],
        // A newer format the open admitted: this build's commits keep the tables it knows, so the file says it is in
        // this build's format again, and the newer build clears the tables it added when it opens the file next (0105).
        newer if newer > SCHEMA_VERSION => {
            binding.schema_version = SCHEMA_VERSION;
            write(tx, &Row::Binding(binding)).await?;
            return Ok(true);
        }
        _ => return Err(StateError::Integrity),
    };
    // The older schema had none of these tables, so no commit wrote what they hold, or an older build that opened a
    // newer file left them as the newer build wrote them, while its own commits changed the rows they speak of.
    for table in added {
        let statement = format!("DELETE FROM {}", table.name());
        sqlx::query(AssertSqlSafe(statement))
            .execute(&mut **tx)
            .await
            .map_err(sql)?;
    }
    // Schemas 2 to 8 kept every row of schema 1's tables as schema 9 does.
    let tables: &[Table] = match binding.schema_version {
        1 => &[Table::Scopes, Table::KeyObjects, Table::KeyPins],
        _ => &[],
    };
    for &table in tables {
        let statement = format!("UPDATE {} SET columns = ? WHERE key = ?", table.name());
        for (key, columns) in digest::read_table(tx, table).await? {
            sqlx::query(AssertSqlSafe(statement.clone()))
                .bind(codec::schema_1_columns(table, &columns).map_err(|_| StateError::Integrity)?)
                .bind(key)
                .execute(&mut **tx)
                .await
                .map_err(sql)?;
        }
    }
    binding.schema_version = SCHEMA_VERSION;
    write(tx, &Row::Binding(binding)).await?;
    Ok(true)
}
