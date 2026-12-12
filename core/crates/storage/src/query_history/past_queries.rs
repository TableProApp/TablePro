use std::collections::HashSet;
use std::time::SystemTime;

use sha2::{Digest, Sha256};
use sqlx::AssertSqlSafe;
use uuid::Uuid;

use super::{
    Bind, ENTRY_COLUMNS, Entry, HistoryFilter, HistoryQuery, QueryHistory, StatusFilter, bound, filter_clauses,
};
use crate::error::StorageError;
use crate::unix_time::to_unix;

pub const PAST_QUERY_NAME_CHARS: usize = 120;
/// What a search reads of a statement, which may be a megabyte of
/// script; `statement` reads it whole when the person opens it.
pub const PAST_QUERY_HEAD_CHARS: usize = 4_096;

// One statement run thousands of times in a row would otherwise read a connection's whole history for one row.
const MOST_RUNS_READ: usize = 5_000;
// Each run read holds its whole statement until it is cut to its head.
const RUNS_PER_READ: usize = 50;

// A statement the person ran, as Open Quickly lists it: the newest run of it on its connection. The key is the same
// for every run of the statement, whitespace around it aside, so the person's recent picks find it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastQuery {
    pub id: i64,
    pub key: String,
    pub connection_id: Uuid,
    pub connection_name: String,
    pub database: Option<String>,
    pub executed_at: SystemTime,
    pub name: String,
    pub head: String,
}

impl QueryHistory {
    // The newest statements typed into the editor or Explain that ran without an error, one row per statement and
    // connection, at most `limit` in all and newest first. Each connection is read apart and the lists interleaved
    // before the cut, so one busy connection does not crowd the rest out.
    pub async fn past_queries(&self, connections: &[Uuid], limit: usize) -> Result<Vec<PastQuery>, StorageError> {
        let mut lists = Vec::with_capacity(connections.len());
        let mut read = HashSet::new();
        for &connection in connections {
            if read.insert(connection) {
                lists.push(self.past_queries_of(connection, limit).await?);
            }
        }
        let mut merged = interleave(lists, limit);
        merged.sort_by(|a, b| b.executed_at.cmp(&a.executed_at).then(b.id.cmp(&a.id)));
        Ok(merged)
    }

    /// A past query's whole statement, `None` once it left the history.
    pub async fn statement(&self, id: i64) -> Result<Option<String>, StorageError> {
        Ok(self
            .fetch_by_ids(&[id])
            .await?
            .into_iter()
            .next()
            .map(|entry| entry.query))
    }

    // Newest first whatever is pinned, so a statement's row is its newest run.
    async fn past_queries_of(&self, connection: Uuid, limit: usize) -> Result<Vec<PastQuery>, StorageError> {
        let mut query = HistoryQuery::from_input("");
        query.connection = Some(connection);
        query.status = StatusFilter::Succeeded;
        query.sources = Some(HistoryFilter::DEFAULT_SOURCES.to_vec());
        let page = RUNS_PER_READ;
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        let mut after = None;
        let mut read = 0;
        while found.len() < limit && read < MOST_RUNS_READ {
            let runs = self.newest_runs(&query, after, page).await?;
            let Some(last) = runs.last() else {
                break;
            };
            after = Some((to_unix(last.executed_at), last.id));
            read += runs.len();
            let more = runs.len() == page;
            found.extend(runs.into_iter().filter_map(|entry| past_query(entry, &mut seen)));
            if !more {
                break;
            }
        }
        found.truncate(limit);
        Ok(found)
    }

    async fn newest_runs(
        &self,
        query: &HistoryQuery,
        after: Option<(i64, i64)>,
        limit: usize,
    ) -> Result<Vec<Entry>, StorageError> {
        let (mut clauses, mut binds) = filter_clauses(query);
        if let Some((executed_at, id)) = after {
            clauses.push("(h.executed_at, h.id) < (?, ?)".to_owned());
            binds.push(Bind::Integer(executed_at));
            binds.push(Bind::Integer(id));
        }
        let mut sql = format!("SELECT {ENTRY_COLUMNS} FROM history h");
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        sql.push_str(" ORDER BY h.executed_at DESC, h.id DESC LIMIT ?");
        binds.push(Bind::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
        let rows = bound(sqlx::query(AssertSqlSafe(sql)), binds)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(Self::row_to_entry).collect()
    }
}

fn past_query(entry: Entry, seen: &mut HashSet<String>) -> Option<PastQuery> {
    let statement = entry.query.trim();
    let name: String = statement
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .chars()
        .take(PAST_QUERY_NAME_CHARS)
        .collect();
    let key = format!("history:{}", hex::encode(Sha256::digest(statement.as_bytes())));
    if !seen.insert(key.clone()) {
        return None;
    }
    Some(PastQuery {
        id: entry.id,
        key,
        connection_id: entry.connection_id,
        connection_name: entry.connection_name,
        database: entry.details.database.filter(|database| !database.is_empty()),
        executed_at: entry.executed_at,
        name,
        head: statement.chars().take(PAST_QUERY_HEAD_CHARS).collect(),
    })
}

fn interleave(lists: Vec<Vec<PastQuery>>, limit: usize) -> Vec<PastQuery> {
    let mut queues: Vec<std::vec::IntoIter<PastQuery>> = lists.into_iter().map(Vec::into_iter).collect();
    let mut merged = Vec::new();
    while merged.len() < limit && !queues.is_empty() {
        queues.retain_mut(|queue| match queue.next() {
            Some(past) if merged.len() < limit => {
                merged.push(past);
                true
            }
            _ => false,
        });
    }
    merged
}

#[cfg(test)]
#[path = "past_queries_tests.rs"]
mod tests;
