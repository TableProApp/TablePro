use std::collections::BTreeSet;
use std::sync::Arc;

use bson::{Bson, Document};
use mongodb::ClientSession;
use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::document::NUMBER_TYPE;
use tablepro_core::value::Value;
use tablepro_core::{
    DriverError, QueryResult, ResultBatch, ResultEvent, ResultSink, RowLimit, ServerNotice, SinkFlow, Truncation,
    send_query_result,
};

use crate::call::ReadStop;
use crate::cells::{cell, push_cell};
use crate::cursor_rows::{EditorLimits, Read};
use crate::endpoint::MongoEndpoint;
use crate::execute::Source;
use crate::field_types::{column_type, shared_type, type_alias};
use crate::shell_command::{Columns, NamedColumn};

/// The columns documents are laid out in, which a layout whose fields
/// are found from the documents adds to.
#[derive(Debug, Clone)]
pub(crate) struct Layout {
    /// The field each column reads.
    keys: Vec<String>,
    /// The name each column shows.
    names: Vec<String>,
    /// Each column shown as Extended JSON whatever its value's type.
    json: Vec<bool>,
    /// Each JSON column of numbers of more than one type.
    numbers: Vec<bool>,
    /// Each column's types so far, for the type the column shows.
    types: Vec<BTreeSet<&'static str>>,
    discovered: bool,
}

impl Layout {
    pub(crate) fn new(columns: &Columns) -> Self {
        let named = match columns {
            Columns::Named(named) => named.clone(),
            Columns::Values(name) => vec![NamedColumn::field(name.clone())],
            Columns::Discovered => Vec::new(),
        };
        Self {
            types: vec![BTreeSet::new(); named.len()],
            json: named.iter().map(|column| column.json).collect(),
            numbers: named.iter().map(|column| column.numbers).collect(),
            names: named.iter().map(|column| column.name.clone()).collect(),
            keys: named.into_iter().map(|column| column.key).collect(),
            discovered: matches!(columns, Columns::Discovered),
        }
    }

    /// Take in a document's fields, and say whether it holds one outside
    /// the columns there were: a found layout adds it, a named one leaves
    /// it out.
    pub(crate) fn learn(&mut self, document: &Document) -> bool {
        let mut outside = false;
        for (key, value) in document {
            let index = match self.keys.iter().position(|known| known == key) {
                Some(index) => index,
                None if self.discovered => {
                    self.keys.push(key.clone());
                    self.names.push(key.clone());
                    self.json.push(false);
                    self.numbers.push(false);
                    self.types.push(BTreeSet::new());
                    outside = true;
                    self.keys.len() - 1
                }
                None => {
                    outside = true;
                    continue;
                }
            };
            self.types[index].insert(type_alias(value));
        }
        outside
    }

    /// A document as a row: each column's field, null where it has none.
    pub(crate) fn row(&self, document: &Document) -> Vec<Value> {
        self.keys
            .iter()
            .zip(&self.json)
            .map(|(key, json)| match (document.get(key), json) {
                (None, _) => Value::Null,
                (Some(value), true) => crate::cells::json(value),
                (Some(value), false) => cell(value),
            })
            .collect()
    }

    // As `row`, with a string or bytes going into the batch from the document. Returns whether the batch is full.
    pub(crate) fn push_row(&self, document: &Document, batch: &mut ResultBatch) -> bool {
        for (column, (key, json)) in self.keys.iter().zip(&self.json).enumerate() {
            match (document.get(key), json) {
                (None, _) => batch.push_null(column),
                (Some(value), true) => batch.push_value(column, crate::cells::json(value)),
                (Some(value), false) => push_cell(batch, column, value),
            }
        }
        batch.end_row()
    }

    pub(crate) fn width(&self) -> usize {
        self.keys.len()
    }

    pub(crate) fn columns(&self) -> Arc<[ResultColumn]> {
        self.names
            .iter()
            .zip(&self.types)
            .zip(self.json.iter().zip(&self.numbers))
            .map(|((name, types), shown)| match shown {
                (true, true) => ResultColumn::new(name.clone(), column_type(NUMBER_TYPE)),
                (true, false) => ResultColumn::new(name.clone(), column_type("object")),
                (false, _) => ResultColumn::new(name.clone(), column_kind(types)),
            })
            .collect()
    }
}

fn column_kind(types: &BTreeSet<&'static str>) -> ColumnType {
    match types.is_empty() {
        true => ColumnType::unknown(),
        false => column_type(shared_type(types)),
    }
}

/// Every document of a source as rows, keeping at most `limit` and
/// reading one more to say whether there were more.
pub(crate) async fn collect(
    endpoint: &MongoEndpoint,
    source: Source,
    session: &mut ClientSession,
    limit: RowLimit,
    stop: &ReadStop,
) -> Result<QueryResult, DriverError> {
    let (documents, columns, truncated) = match source {
        Source::Cursor { cursor, columns } => {
            let mut read = Read::new(endpoint, *cursor, session, stop);
            let mut documents = Vec::new();
            let mut truncated = false;
            while let Some(document) = read.next().await? {
                if documents.len() as u64 == limit.get() {
                    truncated = true;
                    break;
                }
                documents.push(document);
            }
            (documents, columns, truncated)
        }
        Source::Documents { mut documents, columns } => {
            let keep = usize::try_from(limit.get()).unwrap_or(usize::MAX);
            let truncated = documents.len() > keep;
            documents.truncate(keep);
            (documents, columns, truncated)
        }
        Source::Count(count) => (
            vec![bson::doc! { "count": Bson::Int64(i64::try_from(count).unwrap_or(i64::MAX)) }],
            Columns::Discovered,
            false,
        ),
        Source::Write { summary, .. } => (vec![summary], Columns::Discovered, false),
        Source::Used(_) => (Vec::new(), Columns::Discovered, false),
    };
    let mut layout = Layout::new(&columns);
    for document in &documents {
        layout.learn(document);
    }
    let rows = documents.iter().map(|document| layout.row(document)).collect();
    Ok(QueryResult::new(layout.columns(), rows).truncated(truncated))
}

// `collect` a batch at a time, for `Connection::stream_bound`. Columns found from the documents are known only once
// every one is read, so such a read is held whole, as are the documents a reply already holds.
pub(crate) async fn emit_page(
    endpoint: &MongoEndpoint,
    source: Source,
    session: &mut ClientSession,
    limit: RowLimit,
    stop: &ReadStop,
    sink: &mut dyn ResultSink,
) -> Result<(), DriverError> {
    match source {
        Source::Cursor { cursor, columns } if !matches!(columns, Columns::Discovered) => {
            let read = Read::new(endpoint, *cursor, session, stop);
            crate::cursor_rows::stream_page(read, &columns, sink, limit).await
        }
        source => send_query_result(collect(endpoint, source, session, limit, stop).await?, sink).await,
    }
}

/// Stream a source into `sink`, keeping at most `limit` rows when there
/// is one. `sets` counts the result sets the run has opened, which names
/// the `set_index` of the one this source opens.
pub(crate) async fn emit(
    endpoint: &MongoEndpoint,
    source: Source,
    session: &mut ClientSession,
    sink: &mut dyn ResultSink,
    limit: Option<EditorLimits>,
    sets: &mut usize,
    stop: &ReadStop,
) -> Result<(SinkFlow, u64), DriverError> {
    // A reply's documents are already held, and one reply is at most 16 MiB, so only a cursor stops at the byte limit.
    let row_limit = limit.map(|limit| limit.rows);
    let set_index = *sets;
    if !matches!(
        source,
        Source::Used(_)
            | Source::Write {
                unconfirmed: Some(_),
                ..
            }
    ) {
        *sets += 1;
    }
    match source {
        Source::Used(database) => {
            let notice = ServerNotice {
                severity: "INFO".to_owned(),
                message: format!("switched to db {database}"),
                code: None,
                unit: None,
            };
            if sink.accept(ResultEvent::Notice(notice)).await == SinkFlow::ConsumerGone {
                return Ok((SinkFlow::ConsumerGone, 0));
            }
            Ok((
                sink.accept(ResultEvent::CommandCompleted { rows_affected: None }).await,
                0,
            ))
        }
        Source::Write {
            unconfirmed: Some(error),
            ..
        } => Err(error),
        Source::Write { affected, summary, .. } => {
            let (flow, rows) = emit_documents(sink, vec![summary], &Columns::Discovered, row_limit).await;
            if flow == SinkFlow::ConsumerGone {
                return Ok((flow, rows));
            }
            let flow = sink
                .accept(ResultEvent::CommandCompleted {
                    rows_affected: Some(affected),
                })
                .await;
            Ok((flow, rows))
        }
        Source::Count(count) => {
            let counted = bson::doc! { "count": Bson::Int64(i64::try_from(count).unwrap_or(i64::MAX)) };
            Ok(emit_documents(sink, vec![counted], &Columns::Discovered, row_limit).await)
        }
        Source::Documents { documents, columns } => Ok(emit_documents(sink, documents, &columns, row_limit).await),
        Source::Cursor { cursor, columns } => {
            let read = Read::new(endpoint, *cursor, session, stop);
            crate::cursor_rows::stream(read, columns, sink, limit, set_index).await
        }
    }
}

async fn emit_documents(
    sink: &mut dyn ResultSink,
    documents: Vec<Document>,
    columns: &Columns,
    limit: Option<RowLimit>,
) -> (SinkFlow, u64) {
    let mut layout = Layout::new(columns);
    for document in &documents {
        layout.learn(document);
    }
    let total = documents.len() as u64;
    let retained = limit.map_or(total, |limit| limit.get().min(total));
    if sink
        .accept(ResultEvent::ResultSetStarted {
            columns: layout.columns(),
        })
        .await
        == SinkFlow::ConsumerGone
    {
        return (SinkFlow::ConsumerGone, 0);
    }
    // Batches made before the first await: an iterator whose closure lives
    // across one leaves the future no longer `Send` for every lifetime.
    let mut batches = Vec::new();
    let mut batch = ResultBatch::new(layout.width());
    for document in documents.iter().take(usize::try_from(retained).unwrap_or(usize::MAX)) {
        if layout.push_row(document, &mut batch) {
            batches.push(batch.take());
        }
    }
    if !batch.is_empty() {
        batches.push(batch);
    }
    for batch in batches {
        if sink.accept(ResultEvent::Rows(batch)).await == SinkFlow::ConsumerGone {
            return (SinkFlow::ConsumerGone, retained);
        }
    }
    let cut = retained < total;
    if cut && sink.accept(ResultEvent::RowLimitReached { retained }).await == SinkFlow::ConsumerGone {
        return (SinkFlow::ConsumerGone, retained);
    }
    let flow = sink
        .accept(ResultEvent::ResultSetFinished {
            retained,
            total_rows: Some(total),
            truncation: match cut {
                true => Truncation::ReadPastLimit,
                false => Truncation::Complete,
            },
        })
        .await;
    (flow, retained)
}

#[cfg(test)]
mod tests {
    use bson::doc;

    use super::*;

    #[test]
    fn a_found_layout_grows_with_the_fields_documents_bring() {
        let mut layout = Layout::new(&Columns::Discovered);

        assert!(layout.learn(&doc! { "_id": 1_i32, "a": "x" }));
        assert!(!layout.learn(&doc! { "_id": 2_i32 }));
        assert!(layout.learn(&doc! { "_id": 3_i32, "b": true }));

        assert_eq!(
            layout.row(&doc! { "b": false, "_id": 4_i32 }),
            [Value::Int32(4), Value::Null, Value::Bool(false)]
        );
        let names: Vec<String> = layout.columns().iter().map(|column| column.name.clone()).collect();
        assert_eq!(names, ["_id", "a", "b"]);
    }

    #[test]
    fn a_named_layout_keeps_its_columns() {
        let aliased = NamedColumn {
            key: "__field_2".to_owned(),
            ..NamedColumn::field("a.b")
        };
        let nested = NamedColumn {
            json: true,
            ..NamedColumn::field("n")
        };
        let numbers = NamedColumn {
            json: true,
            numbers: true,
            ..NamedColumn::field("q")
        };
        let mut layout = Layout::new(&Columns::Named(vec![
            NamedColumn::field("b"),
            NamedColumn::field("a"),
            aliased,
            nested,
            numbers,
        ]));

        assert!(layout.learn(&doc! { "a": 1_i32, "c": 2_i32 }), "c is outside");
        assert!(!layout.learn(&doc! { "a": 1_i32, "__field_2": 3_i32, "n": 4_i64 }));
        assert_eq!(
            layout.row(&doc! { "a": 1_i32, "__field_2": 3_i32, "n": 4_i64 }),
            [
                Value::Null,
                Value::Int32(1),
                Value::Int32(3),
                Value::Json(tablepro_core::value::JsonText::parse(r#"{"$numberLong": "4"}"#.to_owned()).expect("JSON")),
                Value::Null,
            ]
        );
        let columns = layout.columns();
        let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
        assert_eq!(names, ["b", "a", "a.b", "n", "q"]);
        let types: Vec<&str> = columns.iter().map(|column| column.column_type.name.as_str()).collect();
        assert_eq!(types[3..], ["object", NUMBER_TYPE]);
    }
}
