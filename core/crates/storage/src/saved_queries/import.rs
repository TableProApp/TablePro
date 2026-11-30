// The macOS import's rules (SavedQueryRules.swift): a keyword the query cannot keep is dropped, not the query.

use std::time::SystemTime;

use sqlx::{AssertSqlSafe, Connection, SqliteConnection};
use uuid::Uuid;

use super::keywords::shadows_sql_keyword;
use super::put::scopes_meet;
use super::{MAX_NAME_CHARS, MAX_QUERY_BYTES, NewSavedQuery, SavedQueries, insert, keyword_form, keyword_key};
use crate::StorageError;
use crate::name_rules::{free_name, unnumbered};
use crate::unix_time::to_unix_millis;

#[derive(Debug, Clone)]
pub struct ImportedQuery {
    pub query: NewSavedQuery,
    pub keyword: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeywordDrop {
    InUse,
    Invalid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportOutcome {
    // A name the place holds becomes the first free `<name> (2)`.
    Added {
        id: Uuid,
        name: String,
        keyword: Option<String>,
        dropped: Option<KeywordDrop>,
    },
    // Its name in any case with the same SQL, so an import run again writes nothing twice.
    AlreadySaved,
    TooLarge,
}

struct HeldQuery {
    rowid: i64,
    owner: Option<String>,
    name: String,
    keyword: Option<String>,
}

impl SavedQueries {
    // In order, in one transaction, so a keyword two of them ask for goes to the first.
    pub async fn import(&self, queries: &[ImportedQuery]) -> Result<Vec<ImportOutcome>, StorageError> {
        let mut connection = self.pool.acquire().await?;
        let mut transaction = connection.begin_with(AssertSqlSafe("BEGIN IMMEDIATE")).await?;
        let rows: Vec<(i64, Option<String>, String, Option<String>)> =
            sqlx::query_as("SELECT id, connection_id, name, keyword FROM saved_queries")
                .fetch_all(&mut *transaction)
                .await?;
        let mut held: Vec<HeldQuery> = rows
            .into_iter()
            .map(|(rowid, owner, name, keyword)| HeldQuery {
                rowid,
                owner,
                name,
                keyword,
            })
            .collect();
        let now = to_unix_millis(SystemTime::now());
        let mut outcomes = Vec::with_capacity(queries.len());
        let mut written = Vec::new();
        for imported in queries {
            outcomes.push(import_one(&mut transaction, &mut held, imported, now, &mut written).await?);
        }
        transaction.commit().await?;
        self.wrote(written, []);
        Ok(outcomes)
    }
}

async fn import_one(
    database: &mut SqliteConnection,
    held: &mut Vec<HeldQuery>,
    imported: &ImportedQuery,
    now: i64,
    written: &mut Vec<Uuid>,
) -> Result<ImportOutcome, StorageError> {
    let query = &imported.query;
    if query.query.len() > MAX_QUERY_BYTES {
        return Ok(ImportOutcome::TooLarge);
    }
    let name: String = query.name.trim().chars().take(MAX_NAME_CHARS).collect();
    if name.is_empty() {
        return Err(StorageError::EmptyName);
    }
    let owner = query.connection_id.map(|id| id.to_string());
    if already_saved(database, held, owner.as_deref(), &name, &query.query).await? {
        return Ok(ImportOutcome::AlreadySaved);
    }
    let taken = |candidate: &str| held.iter().any(|other| other.owner == owner && other.name == candidate);
    let name = if taken(&name) { free_name(&name, taken) } else { name };
    let (keyword, dropped) = keyword_verdict(held, imported.keyword.as_deref(), owner.as_deref());
    let saved = NewSavedQuery {
        name: name.clone(),
        ..query.clone()
    };
    let (id, moved) = insert(database, &saved, &name, owner.as_deref(), now).await?;
    let rowid: i64 = sqlx::query_scalar("SELECT id FROM saved_queries WHERE record_id = ?")
        .bind(id.to_string())
        .fetch_one(&mut *database)
        .await?;
    if let Some(word) = &keyword {
        sqlx::query("UPDATE saved_queries SET keyword = ? WHERE id = ?")
            .bind(word)
            .bind(rowid)
            .execute(&mut *database)
            .await?;
    }
    held.push(HeldQuery {
        rowid,
        owner,
        name: name.clone(),
        keyword: keyword.clone(),
    });
    written.extend(moved);
    written.push(id);
    Ok(ImportOutcome::Added {
        id,
        name,
        keyword,
        dropped,
    })
}

async fn already_saved(
    database: &mut SqliteConnection,
    held: &[HeldQuery],
    owner: Option<&str>,
    name: &str,
    sql: &str,
) -> Result<bool, StorageError> {
    let name = name.to_lowercase();
    // A query this import saved before under `<name> (2)` counts, so an import run again writes nothing twice.
    for other in held
        .iter()
        .filter(|other| other.owner.as_deref() == owner && unnumbered(other.name.trim()).to_lowercase() == name)
    {
        let text: String = sqlx::query_scalar("SELECT query FROM saved_queries WHERE id = ?")
            .bind(other.rowid)
            .fetch_one(&mut *database)
            .await?;
        if text.trim() == sql.trim() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn keyword_verdict(
    held: &[HeldQuery],
    requested: Option<&str>,
    owner: Option<&str>,
) -> (Option<String>, Option<KeywordDrop>) {
    let Some(requested) = requested else {
        return (None, None);
    };
    let word = match keyword_form(requested) {
        Ok(Some(word)) => word,
        Ok(None) => return (None, None),
        Err(_) => return (None, Some(KeywordDrop::Invalid)),
    };
    if shadows_sql_keyword(&word) {
        return (None, Some(KeywordDrop::Invalid));
    }
    let key = keyword_key(&word);
    let in_use = held.iter().any(|other| {
        scopes_meet(other.owner.as_deref(), owner)
            && other.keyword.as_deref().is_some_and(|held| keyword_key(held) == key)
    });
    if in_use {
        return (None, Some(KeywordDrop::InUse));
    }
    (Some(word), None)
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
