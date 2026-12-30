use std::sync::Arc;

use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::keyspace::{KeyCursor, KeyPage, KeyTtl, KeyWindow};
use tablepro_core::meta::KeyKind;
use tablepro_core::value::{JsonText, Value};
use tablepro_core::{DriverError, QueryResult, StopRequest};

use crate::client::KafkaClient;

/// How many bytes one fetch asks a partition for. A window keeps at most
/// the window's limit; the byte budget stops a single fetch from reading a
/// whole partition into memory.
const FETCH_BYTES: i32 = 1024 * 1024;

/// One window of the topic `name`: a page of messages from one partition,
/// in offset order. `None` when the topic is gone. Each window reads one
/// partition; when it runs out, the next cursor moves to the next
/// partition, so paging walks the whole topic in partition order.
pub(crate) async fn read_topic(
    client: &KafkaClient,
    name: &str,
    window: &KeyWindow,
    stop: &StopRequest,
) -> Result<Option<KeyPage>, DriverError> {
    if stop.is_requested() {
        return Err(crate::connection::stopped(stop));
    }
    let Some(partitions) = partitions_of(client, name).await? else {
        return Ok(None);
    };
    if partitions.is_empty() {
        return Ok(Some(empty_page()));
    }

    let (partition, offset) = position(&window.cursor, partitions[0]);
    let Some(index) = partitions.iter().position(|p| *p == partition) else {
        return Ok(Some(empty_page()));
    };
    let bounds = client.bounds(name, partition).await?;
    let start = offset.max(bounds.earliest);

    let limit = usize::try_from(window.limit.get()).unwrap_or(usize::MAX);
    let fetched = if start < bounds.latest {
        client.fetch(name, partition, start, FETCH_BYTES).await?
    } else {
        Vec::new()
    };

    let mut rows = Vec::with_capacity(fetched.len().min(limit));
    let mut last = None;
    for record in fetched.into_iter().take(limit) {
        last = Some(record.offset);
        rows.push(row(partition, &record));
    }

    let length = topic_length(client, name, &partitions).await?;
    let next = next_cursor(&partitions, index, partition, last, bounds.latest);
    let columns: Arc<[ResultColumn]> = Arc::from(message_columns());
    Ok(Some(KeyPage {
        kind: KeyKind::Stream,
        type_name: "topic".to_owned(),
        ttl: KeyTtl::Persistent,
        length: Some(length),
        rows: QueryResult::new(columns, rows),
        next,
    }))
}

async fn partitions_of(client: &KafkaClient, name: &str) -> Result<Option<Vec<i32>>, DriverError> {
    let topics = client.list_topics().await?;
    Ok(topics.into_iter().find(|topic| topic.name == name).map(|topic| {
        let mut partitions = topic.partitions;
        partitions.sort_unstable();
        partitions
    }))
}

async fn topic_length(client: &KafkaClient, name: &str, partitions: &[i32]) -> Result<u64, DriverError> {
    let mut total = 0_u64;
    for &partition in partitions {
        total = total.saturating_add(client.bounds(name, partition).await?.message_count());
    }
    Ok(total)
}

fn row(partition: i32, record: &rskafka::record::RecordAndOffset) -> Vec<Value> {
    vec![
        Value::Int(i64::from(partition)),
        Value::Int(record.offset),
        Value::Int(record.record.timestamp.timestamp_millis()),
        bytes_cell(record.record.key.as_deref()),
        bytes_cell(record.record.value.as_deref()),
        headers_cell(&record.record.headers),
    ]
}

/// A key or value as text, read as UTF-8 and left lossy when it is not.
/// A binary payload reads as replacement characters in this pass.
fn bytes_cell(bytes: Option<&[u8]>) -> Value {
    match bytes {
        None => Value::Null,
        Some(bytes) => Value::Text(String::from_utf8_lossy(bytes).into_owned()),
    }
}

fn headers_cell(headers: &std::collections::BTreeMap<String, Vec<u8>>) -> Value {
    if headers.is_empty() {
        return Value::Null;
    }
    #[expect(clippy::disallowed_types, reason = "builds a JSON object from headers, then normalizes through JsonText")]
    let object: serde_json::Map<String, serde_json::Value> = headers
        .iter()
        .map(|(name, value)| {
            (
                name.clone(),
                serde_json::Value::String(String::from_utf8_lossy(value).into_owned()),
            )
        })
        .collect();
    match JsonText::parse(serde_json::Value::Object(object).to_string()) {
        Ok(json) => Value::Json(json),
        Err(_) => Value::Null,
    }
}

/// Where the next window starts: the next offset in this partition while
/// it has more, else the next partition's start, else the end.
fn next_cursor(
    partitions: &[i32],
    index: usize,
    partition: i32,
    last: Option<i64>,
    latest: i64,
) -> Option<KeyCursor> {
    if let Some(last) = last
        && last + 1 < latest
    {
        return Some(tagged(partition, last + 1));
    }
    partitions.get(index + 1).map(|&next| tagged(next, 0))
}

fn tagged(partition: i32, offset: i64) -> KeyCursor {
    KeyCursor::new(format!("kafka:{partition}:{offset}"))
}

/// A cursor's partition and offset, or the first partition from its start
/// when the cursor is empty or was written for another key.
fn position(cursor: &KeyCursor, first: i32) -> (i32, i64) {
    let parse = || {
        let rest = cursor.as_str().strip_prefix("kafka:")?;
        let (partition, offset) = rest.split_once(':')?;
        Some((partition.parse().ok()?, offset.parse().ok()?))
    };
    parse().unwrap_or((first, 0))
}

fn empty_page() -> KeyPage {
    KeyPage {
        kind: KeyKind::Stream,
        type_name: "topic".to_owned(),
        ttl: KeyTtl::Persistent,
        length: Some(0),
        rows: QueryResult::new(Arc::from(message_columns()), Vec::new()),
        next: None,
    }
}

fn message_columns() -> Vec<ResultColumn> {
    ["partition", "offset", "timestamp", "key", "value", "headers"]
        .into_iter()
        .map(|name| ResultColumn::new(name, ColumnType::unknown()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_round_trips_its_partition_and_offset() {
        assert_eq!(position(&tagged(3, 42), 0), (3, 42));
    }

    #[test]
    fn an_empty_or_foreign_cursor_starts_the_first_partition() {
        assert_eq!(position(&KeyCursor::start(), 2), (2, 0));
        assert_eq!(position(&KeyCursor::new("list:7"), 2), (2, 0));
    }

    #[test]
    fn the_next_cursor_advances_within_a_partition_then_across_them() {
        assert_eq!(next_cursor(&[0, 1], 0, 0, Some(5), 100), Some(tagged(0, 6)));
        assert_eq!(next_cursor(&[0, 1], 0, 0, Some(99), 100), Some(tagged(1, 0)));
        assert_eq!(next_cursor(&[0, 1], 1, 1, Some(99), 100), None);
    }
}
