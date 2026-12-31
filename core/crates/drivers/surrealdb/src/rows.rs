//! A SurrealDB statement result as columns and rows. A `SELECT` answers an
//! array of records; the columns are the union of the records' fields, the
//! record id first. A non-record answer (a count, a scalar, an array of
//! scalars) shows under one `result` column.

use std::sync::Arc;

use serde_json::Value as Json;
use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::value::Value;
use tablepro_core::{DriverError, QueryResult, ResultSink, RowLimit, send_query_result};

/// The field a record is named by.
pub(crate) const ID: &str = "id";

/// A single-column answer shows under this name.
const SCALAR: &str = "result";

/// The columns and rows a statement result lays out.
pub(crate) fn flatten(result: Json) -> (Arc<[ResultColumn]>, Vec<Vec<Value>>) {
    let records = match result {
        Json::Array(entries) => entries,
        Json::Null => Vec::new(),
        other => vec![other],
    };
    if records.iter().all(Json::is_object) && !records.is_empty() {
        return object_rows(records);
    }
    let columns: Arc<[ResultColumn]> = Arc::from([ResultColumn::new(SCALAR, ColumnType::unknown())]);
    let rows = records
        .into_iter()
        .map(|entry| vec![crate::value::decode(entry)])
        .collect();
    (columns, rows)
}

fn object_rows(records: Vec<Json>) -> (Arc<[ResultColumn]>, Vec<Vec<Value>>) {
    let keys = column_keys(&records);
    let columns: Arc<[ResultColumn]> = keys
        .iter()
        .map(|key| ResultColumn::new(key.clone(), ColumnType::unknown()))
        .collect();
    let rows = records
        .into_iter()
        .map(|record| match record {
            Json::Object(object) => keys
                .iter()
                .map(|key| object.get(key).cloned().map_or(Value::Null, crate::value::decode))
                .collect(),
            _ => keys.iter().map(|_| Value::Null).collect(),
        })
        .collect();
    (columns, rows)
}

/// The union of the records' fields, the id first, then in first-seen
/// order.
fn column_keys(records: &[Json]) -> Vec<String> {
    let mut keys = Vec::new();
    let has_id = records
        .iter()
        .any(|record| matches!(record, Json::Object(object) if object.contains_key(ID)));
    if has_id {
        keys.push(ID.to_owned());
    }
    for record in records {
        let Json::Object(object) = record else { continue };
        for key in object.keys() {
            if key != ID && !keys.iter().any(|known| known == key) {
                keys.push(key.clone());
            }
        }
    }
    keys
}

/// Keep at most `limit` rows and say whether there were more.
pub(crate) async fn emit(result: Json, limit: RowLimit, sink: &mut dyn ResultSink) -> Result<(), DriverError> {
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

    #[test]
    fn records_lay_out_with_the_id_first_and_missing_fields_null() {
        let (columns, rows) = flatten(json!([
            {"id": "person:ann", "name": "Ann"},
            {"id": "person:bo", "age": 30}
        ]));

        let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
        assert_eq!(names, ["id", "name", "age"]);
        assert_eq!(rows[1][1], Value::Null);
        assert_eq!(rows[0][1], Value::Text("Ann".to_owned()));
    }

    #[test]
    fn a_scalar_answer_shows_under_one_column() {
        let (columns, rows) = flatten(json!([1, 2, 3]));
        assert_eq!(columns.len(), 1);
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn a_count_reads_its_number() {
        assert_eq!(count(&json!([{"count": 42}])), 42);
        assert_eq!(count(&json!([{"total": 7}])), 7);
    }
}
