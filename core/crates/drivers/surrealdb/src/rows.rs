//! A SurrealDB statement result as columns and rows. A `SELECT` answers an
//! array of records; the columns are the union of the records' fields, the
//! record id first. A non-record answer (a count, a scalar, an array of
//! scalars) shows under one `result` column.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value as Json;
use serde_json::value::RawValue;
use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::value::Value;
use tablepro_core::{DriverError, QueryResult, ResultSink, RowLimit, send_query_result};

use crate::rpc::lead;

/// The field a record is named by.
pub(crate) const ID: &str = "id";

/// A single-column answer shows under this name.
const SCALAR: &str = "result";

/// The columns and rows a statement result lays out.
pub(crate) fn flatten(result: Box<RawValue>) -> (Arc<[ResultColumn]>, Vec<Vec<Value>>) {
    let records = records_of(result);
    if !records.is_empty() && records.iter().all(|record| lead(record) == Some(b'{')) {
        return object_rows(records);
    }
    let columns: Arc<[ResultColumn]> = Arc::from([ResultColumn::new(SCALAR, ColumnType::unknown())]);
    let rows = records
        .into_iter()
        .map(|entry| vec![crate::value::decode(&entry)])
        .collect();
    (columns, rows)
}

/// The records a result lays out: an array's entries, nothing for a null, or
/// the value itself as one row.
fn records_of(result: Box<RawValue>) -> Vec<Box<RawValue>> {
    match lead(&result) {
        Some(b'[') => match serde_json::from_str::<Vec<Box<RawValue>>>(result.get()) {
            Ok(entries) => entries,
            Err(_) => vec![result],
        },
        Some(b'n') => Vec::new(),
        _ => vec![result],
    }
}

fn object_rows(records: Vec<Box<RawValue>>) -> (Arc<[ResultColumn]>, Vec<Vec<Value>>) {
    let records: Vec<BTreeMap<String, Box<RawValue>>> = records
        .iter()
        .map(|record| serde_json::from_str(record.get()).unwrap_or_default())
        .collect();
    let keys = column_keys(&records);
    let columns: Arc<[ResultColumn]> = keys
        .iter()
        .map(|key| ResultColumn::new(key.clone(), ColumnType::unknown()))
        .collect();
    let rows = records
        .into_iter()
        .map(|record| {
            keys.iter()
                .map(|key| record.get(key).map_or(Value::Null, |value| crate::value::decode(value)))
                .collect()
        })
        .collect();
    (columns, rows)
}

/// The union of the records' fields, the id first, then in first-seen
/// order.
fn column_keys(records: &[BTreeMap<String, Box<RawValue>>]) -> Vec<String> {
    let mut keys = Vec::new();
    let has_id = records.iter().any(|record| record.contains_key(ID));
    if has_id {
        keys.push(ID.to_owned());
    }
    for record in records {
        for key in record.keys() {
            if key != ID && !keys.iter().any(|known| known == key) {
                keys.push(key.clone());
            }
        }
    }
    keys
}

/// Keep at most `limit` rows and say whether there were more.
pub(crate) async fn emit(result: Box<RawValue>, limit: RowLimit, sink: &mut dyn ResultSink) -> Result<(), DriverError> {
    let (columns, mut rows) = flatten(result);
    let keep = usize::try_from(limit.get()).unwrap_or(usize::MAX);
    let truncated = rows.len() > keep;
    rows.truncate(keep);
    send_query_result(QueryResult::new(columns, rows).truncated(truncated), sink).await
}

/// The number a count query answered, read from `count` or `total`.
pub(crate) fn count(result: &Json) -> u64 {
    let first = match result {
        Json::Array(entries) => entries.first(),
        other => Some(other),
    };
    let Some(Json::Object(object)) = first else {
        return 0;
    };
    object
        .get("count")
        .or_else(|| object.get("total"))
        .and_then(Json::as_u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_types,
        reason = "fixtures build answers with json!; key order is irrelevant to the assertions"
    )]

    use serde_json::json;

    use super::*;

    fn raw(value: Json) -> Box<RawValue> {
        serde_json::value::to_raw_value(&value).expect("raw JSON")
    }

    #[test]
    fn records_lay_out_with_the_id_first_and_missing_fields_null() {
        let (columns, rows) = flatten(raw(json!([
            {"id": "person:ann", "name": "Ann"},
            {"id": "person:bo", "age": 30}
        ])));

        let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
        assert_eq!(names, ["id", "name", "age"]);
        assert_eq!(rows[1][1], Value::Null);
        assert_eq!(rows[0][1], Value::Text("Ann".to_owned()));
    }

    #[test]
    fn a_scalar_answer_shows_under_one_column() {
        let (columns, rows) = flatten(raw(json!([1, 2, 3])));
        assert_eq!(columns.len(), 1);
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn a_count_reads_its_number() {
        assert_eq!(count(&json!([{"count": 42}])), 42);
        assert_eq!(count(&json!([{"total": 7}])), 7);
    }
}
