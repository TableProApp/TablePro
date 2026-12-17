// The macOS app's keyword rules: SavedQueryRules.swift and SQLFavoriteStorage.swift's keyword map.

use std::collections::HashSet;

use sqlx::Row;
use uuid::Uuid;

use super::{MAX_KEYWORD_CHARS, SavedQueries, SavedQuery, keyword_form, keyword_key, row_to_saved_query};
use crate::StorageError;

// A keyword that is one of these would outrank the SQL word in completion.
const SQL_WORDS: [&str; 34] = [
    "select", "from", "where", "insert", "update", "delete", "create", "drop", "alter", "join", "on", "and", "or",
    "not", "in", "like", "between", "order", "group", "having", "limit", "set", "values", "into", "as", "is", "null",
    "true", "false", "case", "when", "then", "else", "end",
];

pub fn shadows_sql_keyword(keyword: &str) -> bool {
    let word = keyword.to_lowercase();
    SQL_WORDS.contains(&word.as_str())
}

// What the macOS keyword field says as a keyword is typed, its first rule that applies; each app words it. Only
// `ShadowsSqlWord` still saves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeywordCheck {
    Valid,
    HasWhitespace,
    Invalid { max: usize },
    Taken,
    ShadowsSqlWord,
}

// `available` says whether `keyword_available` let the keyword go where its query shows.
pub fn keyword_check(trimmed: &str, available: bool) -> KeywordCheck {
    if trimmed.is_empty() {
        return KeywordCheck::Valid;
    }
    if trimmed.chars().any(char::is_whitespace) {
        return KeywordCheck::HasWhitespace;
    }
    if keyword_form(trimmed).is_err() {
        return KeywordCheck::Invalid { max: MAX_KEYWORD_CHARS };
    }
    if !available {
        return KeywordCheck::Taken;
    }
    if shadows_sql_keyword(trimmed) {
        return KeywordCheck::ShadowsSqlWord;
    }
    KeywordCheck::Valid
}

// The connection's own query keeps a keyword before one with no connection, then the one created first.
pub fn expanding_in(queries: &[SavedQuery], connection: Option<Uuid>) -> Vec<&SavedQuery> {
    let mut shown: Vec<&SavedQuery> = queries
        .iter()
        .filter(|query| query.keyword.is_some())
        .filter(|query| query.connection_id.is_none() || query.connection_id == connection)
        .collect();
    shown.sort_by(|left, right| {
        (left.connection_id.is_none(), left.created_at, left.id.as_bytes()).cmp(&(
            right.connection_id.is_none(),
            right.created_at,
            right.id.as_bytes(),
        ))
    });
    let mut seen = HashSet::new();
    shown
        .into_iter()
        .filter(|query| {
            query
                .keyword
                .as_deref()
                .is_some_and(|word| seen.insert(keyword_key(word)))
        })
        .collect()
}

impl SavedQueries {
    pub async fn with_keywords(&self) -> Result<Vec<SavedQuery>, StorageError> {
        sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM saved_queries WHERE keyword IS NOT NULL ORDER BY (connection_id IS NULL), created_at, record_id"
        ))
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(row_to_saved_query)
        .collect()
    }

    // The check for `keyword` typed for a query of `connection`, the query `excluding` itself; availability is read only
    // for a word that could be stored.
    pub async fn check_keyword(
        &self,
        keyword: &str,
        connection: Option<Uuid>,
        excluding: Option<Uuid>,
    ) -> Result<KeywordCheck, StorageError> {
        let trimmed = keyword.trim();
        let available = match keyword_form(trimmed) {
            Ok(Some(_)) => self.keyword_available(trimmed, connection, excluding).await?,
            _ => true,
        };
        Ok(keyword_check(trimmed, available))
    }

    // What `set_keyword` would take, for a field that checks as it is typed.
    pub async fn keyword_available(
        &self,
        keyword: &str,
        connection: Option<Uuid>,
        excluding: Option<Uuid>,
    ) -> Result<bool, StorageError> {
        let Some(word) = super::keyword_form(keyword)? else {
            return Ok(true);
        };
        let held = sqlx::query(
            "SELECT record_id, keyword FROM saved_queries WHERE keyword IS NOT NULL \
             AND (?1 IS NULL OR connection_id = ?1 OR connection_id IS NULL)",
        )
        .bind(connection.map(|id| id.to_string()))
        .fetch_all(&self.pool)
        .await?;
        let excluding = excluding.map(|id| id.to_string());
        let key = keyword_key(&word);
        for row in &held {
            if excluding.as_deref() == Some(row.try_get::<&str, _>("record_id")?) {
                continue;
            }
            if keyword_key(row.try_get::<&str, _>("keyword")?) == key {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
#[path = "keywords_tests.rs"]
mod tests;
