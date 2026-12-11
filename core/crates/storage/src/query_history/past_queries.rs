use std::collections::HashSet;
use std::time::SystemTime;

use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{Entry, HistoryFilter, HistoryPageRequest, HistoryQuery, QueryHistory, StatusFilter};
use crate::error::StorageError;

pub const PAST_QUERY_NAME_CHARS: usize = 120;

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
    pub query: String,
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

    async fn past_queries_of(&self, connection: Uuid, limit: usize) -> Result<Vec<PastQuery>, StorageError> {
        let mut query = HistoryQuery::from_input("");
        query.connection = Some(connection);
        query.status = StatusFilter::Succeeded;
        query.sources = Some(HistoryFilter::DEFAULT_SOURCES.to_vec());
        let page = self.search_page(&query, HistoryPageRequest::first(limit)).await?;
        let mut seen = HashSet::new();
        Ok(page
            .entries
            .into_iter()
            .filter_map(|entry| past_query(entry, &mut seen))
            .collect())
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
    if !seen.insert(statement.to_owned()) {
        return None;
    }
    let key = format!("history:{}", hex::encode(Sha256::digest(statement.as_bytes())));
    Some(PastQuery {
        id: entry.id,
        key,
        connection_id: entry.connection_id,
        connection_name: entry.connection_name,
        database: entry.details.database.filter(|database| !database.is_empty()),
        executed_at: entry.executed_at,
        name,
        query: entry.query,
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
