//! An R2 SQL result body into a `QueryResult` or a sink.
//!
//! The API answers one JSON reply, not a stream, so a whole result is in
//! hand before a row goes out. One reply holds at most 10,000 rows, so a
//! reply that long may be the server's own ceiling rather than the end of
//! the table, and the result is marked cut.

use std::sync::Arc;

use tablepro_core::column::ResultColumn;
use tablepro_core::{DriverError, QueryResult, ReadEmitter, ResultSink, RowLimit, StreamSummary, Value};

use crate::value_map::{self, ReadKind};
use crate::wire::{self, Field, QueryBody};

/// The most rows one R2 SQL reply carries. A reply this long may have hit
/// the ceiling with more rows behind it.
pub(crate) const ENGINE_MAX_ROWS: usize = 10_000;

struct Shape {
    columns: Arc<[ResultColumn]>,
    read_kinds: Vec<ReadKind>,
}

impl Shape {
    fn of(schema: &[Field]) -> Self {
        Self {
            columns: schema
                .iter()
                .map(|field| ResultColumn::new(field.name.clone(), value_map::column_type(&field.type_name)))
                .collect(),
            read_kinds: schema
                .iter()
                .map(|field| value_map::read_kind(&field.type_name))
                .collect(),
        }
    }

    /// One row's values, in schema order. A key the row leaves out reads
    /// as NULL.
    fn row(&self, schema: &[Field], row: &wire::Row) -> Result<Vec<Value>, DriverError> {
        schema
            .iter()
            .zip(&self.read_kinds)
            .map(|(field, kind)| match row.get(&field.name) {
                None => Ok(Value::Null),
                Some(raw) => wire::scalar(raw)
                    .map(|scalar| value_map::decode(scalar, *kind))
                    .map_err(|error| DriverError::Decode {
                        column: field.name.clone(),
                        detail: error.to_string(),
                    }),
            })
            .collect()
    }
}

/// Whether a reply of `returned` rows was cut, either by the caller's
/// limit or by the engine's own ceiling.
fn cut(returned: usize, kept: usize) -> bool {
    returned > kept || returned >= ENGINE_MAX_ROWS
}

/// A read the app built, kept to `limit` rows.
pub(crate) fn to_query_result(body: QueryBody, limit: RowLimit) -> Result<QueryResult, DriverError> {
    let shape = Shape::of(&body.schema);
    let kept = usize::try_from(limit.get()).unwrap_or(usize::MAX).min(body.rows.len());
    let truncated = cut(body.rows.len(), kept);
    let rows = body.rows[..kept]
        .iter()
        .map(|row| shape.row(&body.schema, row))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(QueryResult::new(shape.columns, rows).truncated(truncated))
}

/// A generated read kept to `limit` rows, into the sink.
pub(crate) async fn stream_bound(
    body: QueryBody,
    limit: RowLimit,
    sink: &mut dyn ResultSink,
) -> Result<(), DriverError> {
    emit(body, Some(limit), sink).await.map(|_| ())
}

/// Every row of a read, with no limit (`Connection::stream_read`).
pub(crate) async fn stream_read(body: QueryBody, sink: &mut dyn ResultSink) -> Result<StreamSummary, DriverError> {
    emit(body, None, sink).await.map(StreamSummary::new)
}

/// The single number a count returned.
pub(crate) fn count(body: &QueryBody) -> Result<u64, DriverError> {
    let shape = Shape::of(&body.schema);
    let first = body
        .rows
        .first()
        .ok_or_else(|| DriverError::Protocol("the count returned no row".to_owned()))?;
    let values = shape.row(&body.schema, first)?;
    match values.first() {
        Some(Value::Text(text)) => text
            .trim()
            .parse::<u64>()
            .map_err(|_| DriverError::Protocol(format!("a row count read as {text:?}"))),
        other => Err(DriverError::Protocol(format!("a row count read as {other:?}"))),
    }
}

async fn emit(body: QueryBody, limit: Option<RowLimit>, sink: &mut dyn ResultSink) -> Result<u64, DriverError> {
    let shape = Shape::of(&body.schema);
    let returned = body.rows.len();
    let keep = limit.map_or(returned, |limit| {
        usize::try_from(limit.get()).unwrap_or(usize::MAX).min(returned)
    });
    let mut emitter = ReadEmitter::new(sink);
    emitter.start(shape.columns.clone()).await?;
    for row in &body.rows[..keep] {
        emitter.row(shape.row(&body.schema, row)?).await?;
    }
    // The sink reads the cut from the finish, as it does for every driver.
    emitter.finish_with(cut(returned, keep)).await?;
    Ok(emitter.rows())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(rows: usize) -> QueryBody {
        let schema: Vec<Field> =
            serde_json::from_str(r#"[{"name":"n","descriptor":{"type":{"name":"int64"}}}]"#).expect("schema");
        let rows = (0..rows)
            .map(|n| serde_json::from_str(&format!(r#"{{"n":{n}}}"#)).expect("row"))
            .collect();
        QueryBody { schema, rows }
    }

    #[test]
    fn a_result_keeps_at_most_the_limit_and_marks_the_cut() {
        let result = to_query_result(body(5), RowLimit::new(3).expect("a limit")).expect("a result");

        assert_eq!(result.row_count(), 3);
        assert!(result.truncated);
        assert_eq!(result.cell(0, 0), Some(&Value::Text("0".to_owned())));
    }

    #[test]
    fn a_full_result_is_not_cut() {
        let result = to_query_result(body(2), RowLimit::new(10).expect("a limit")).expect("a result");

        assert_eq!(result.row_count(), 2);
        assert!(!result.truncated);
    }

    #[test]
    fn a_reply_at_the_engine_ceiling_is_treated_as_cut() {
        assert!(cut(ENGINE_MAX_ROWS, ENGINE_MAX_ROWS));
        assert!(!cut(ENGINE_MAX_ROWS - 1, ENGINE_MAX_ROWS - 1));
    }

    #[test]
    fn a_count_reads_the_first_cell_as_a_number() {
        assert_eq!(count(&body(1)).ok(), Some(0));
    }
}
