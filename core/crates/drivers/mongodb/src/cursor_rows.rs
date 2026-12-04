use std::sync::Arc;

use bson::Document;
use mongodb::{ClientSession, SessionCursor};
use tablepro_core::column::ResultColumn;
use tablepro_core::{
    ByteLimit, DriverError, LossPhase, ResultBatch, ResultEvent, ResultSink, RowLimit, SinkFlow, Truncation,
};

use crate::call::ReadStop;
use crate::endpoint::MongoEndpoint;
use crate::rows::Layout;
use crate::shell_command::Columns;

// Found columns hold every kept document before the first event, so no sink can stop them at the byte limit.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EditorLimits {
    pub(crate) rows: RowLimit,
    pub(crate) bytes: ByteLimit,
}

/// Stream a cursor into `sink` as the result set `set_index`. With a
/// `limit`, as an editor reads, at most that many documents are kept; with
/// none, as an export reads, every one, under columns fixed before the
/// first row.
pub(crate) async fn stream(
    read: Read<'_>,
    columns: Columns,
    sink: &mut dyn ResultSink,
    limit: Option<EditorLimits>,
    set_index: usize,
) -> Result<(SinkFlow, u64), DriverError> {
    let discovered = matches!(columns, Columns::Discovered);
    match (limit, discovered) {
        (Some(limit), true) => discovered_kept(read, columns, sink, limit).await,
        (Some(limit), false) => named_kept(read, columns, sink, limit.rows, set_index).await,
        (None, _) => every(read, columns, sink).await,
    }
}

/// A cursor, the session it reads in, and the stop of the call that
/// reads it.
pub(crate) struct Read<'a> {
    endpoint: &'a MongoEndpoint,
    cursor: SessionCursor<Document>,
    session: &'a mut ClientSession,
    stop: &'a ReadStop,
}

impl<'a> Read<'a> {
    pub(crate) fn new(
        endpoint: &'a MongoEndpoint,
        cursor: SessionCursor<Document>,
        session: &'a mut ClientSession,
        stop: &'a ReadStop,
    ) -> Self {
        Self {
            endpoint,
            cursor,
            session,
            stop,
        }
    }

    /// The next document, `None` once the cursor is spent. A stopped read
    /// asks for no more until the server answers the stop, and one the
    /// server refused ends here, where dropping the cursor closes it.
    pub(crate) async fn next(&mut self) -> Result<Option<Document>, DriverError> {
        self.stop.before_more().await?;
        match self.cursor.advance(self.session).await {
            Ok(true) => crate::nested_document::current_document(&self.cursor).map(Some),
            Ok(false) => Ok(None),
            Err(error) => Err(self.endpoint.explain(&error, LossPhase::Statement).await),
        }
    }

    // The BSON size of the document `next` returned last.
    fn current_bytes(&self) -> u64 {
        self.cursor.current().as_bytes().len() as u64
    }
}

// One set's rows on their way to the sink. A batch goes once `ResultBatch::is_full` says, by its rows or its bytes, so
// large documents never pile up before the sink sees them.
struct OpenSet<'s> {
    sink: &'s mut dyn ResultSink,
    layout: Layout,
    batch: ResultBatch,
    announced: Option<Arc<[ResultColumn]>>,
    retained: u64,
}

impl<'s> OpenSet<'s> {
    fn new(sink: &'s mut dyn ResultSink, columns: &Columns) -> Self {
        let layout = Layout::new(columns);
        Self {
            batch: ResultBatch::new(layout.width()),
            sink,
            layout,
            announced: None,
            retained: 0,
        }
    }

    // A field a found layout adds widens the batch, and the rows before it read null there, as `Layout::row` gives.
    fn learn(&mut self, document: &Document) -> bool {
        let outside = self.layout.learn(document);
        if self.batch.width() < self.layout.width() {
            self.batch.set_width(self.layout.width());
        }
        outside
    }

    // Returns whether the batch is full.
    fn push(&mut self, document: &Document) -> bool {
        self.retained += 1;
        self.layout.push_row(document, &mut self.batch)
    }

    fn started(&self) -> bool {
        self.announced.is_some()
    }

    // The set starts with the types the documents of its first batch hold.
    async fn send(&mut self) -> SinkFlow {
        if self.announced.is_none() {
            let columns = self.layout.columns();
            self.announced = Some(columns.clone());
            if self.sink.accept(ResultEvent::ResultSetStarted { columns }).await == SinkFlow::ConsumerGone {
                return SinkFlow::ConsumerGone;
            }
        }
        if self.batch.is_empty() {
            return SinkFlow::Continue;
        }
        self.sink.accept(ResultEvent::Rows(self.batch.take())).await
    }

    // The types documents after the first batch brought.
    async fn resolve(&mut self, set_index: usize) -> SinkFlow {
        let columns = self.layout.columns();
        if self.announced.as_ref() == Some(&columns) {
            return SinkFlow::Continue;
        }
        self.sink
            .accept(ResultEvent::ColumnsResolved { set_index, columns })
            .await
    }
}

// Up to `limit` documents into the set, and one more, never laid out, that says whether the result was cut. `None`
// once the sink is gone.
async fn keep_up_to(
    read: &mut Read<'_>,
    set: &mut OpenSet<'_>,
    limit: RowLimit,
) -> Result<Option<Truncation>, DriverError> {
    loop {
        let Some(document) = read.next().await? else {
            return Ok(Some(Truncation::Complete));
        };
        if set.retained == limit.get() {
            return Ok(Some(Truncation::ReadPastLimit));
        }
        set.learn(&document);
        if set.push(&document) && set.send().await == SinkFlow::ConsumerGone {
            return Ok(None);
        }
    }
}

/// At most `limit` documents under columns found from them. A later
/// document can add a column, so the documents kept are all read before
/// the first row is shown. One more says whether the result was cut, and
/// dropping the cursor closes it on the server, so the rest is never read.
async fn discovered_kept(
    mut read: Read<'_>,
    columns: Columns,
    sink: &mut dyn ResultSink,
    limit: EditorLimits,
) -> Result<(SinkFlow, u64), DriverError> {
    let mut documents = Vec::new();
    let mut end = Truncation::Complete;
    // The document that crosses the byte limit is kept whole, as the session's sink keeps a row.
    let mut held: u64 = 0;
    let failed = loop {
        let document = match read.next().await {
            Ok(Some(document)) => document,
            Ok(None) => break None,
            Err(error) => break Some(error),
        };
        if documents.len() as u64 == limit.rows.get() {
            end = Truncation::ReadPastLimit;
            break None;
        }
        if held >= limit.bytes.get() {
            end = Truncation::ByteLimit;
            break None;
        }
        held = held.saturating_add(read.current_bytes());
        documents.push(document);
    };
    drop(read);
    let failed = match failed {
        Some(error) if documents.is_empty() => return Err(error),
        failed => failed,
    };
    let mut set = OpenSet::new(sink, &columns);
    for document in &documents {
        set.learn(document);
    }
    for document in &documents {
        if set.push(document) && set.send().await == SinkFlow::ConsumerGone {
            return Ok((SinkFlow::ConsumerGone, set.retained));
        }
    }
    if set.send().await == SinkFlow::ConsumerGone {
        return Ok((SinkFlow::ConsumerGone, set.retained));
    }
    // A stop or an error ended the read: the documents before it still go, in a set that gets no end.
    if let Some(error) = failed {
        return Err(error);
    }
    let retained = set.retained;
    Ok((close(set.sink, retained, end).await, retained))
}

/// At most `limit` documents under columns a projection names, a batch at
/// a time, each accepted before the next is read. The set starts with the
/// types its first batch holds, and ends with `ColumnsResolved` when the
/// rows after it hold others. One more document says whether the result
/// was cut, and dropping the cursor closes it on the server, so the rest is
/// never read.
async fn named_kept(
    mut read: Read<'_>,
    columns: Columns,
    sink: &mut dyn ResultSink,
    limit: RowLimit,
    set_index: usize,
) -> Result<(SinkFlow, u64), DriverError> {
    let mut set = OpenSet::new(sink, &columns);
    let kept = keep_up_to(&mut read, &mut set, limit).await;
    drop(read);
    let end = match kept {
        Ok(Some(end)) => end,
        Ok(None) => return Ok((SinkFlow::ConsumerGone, set.retained)),
        // A stop or an error ended the read: the rows before it still go, in a set that gets no end.
        Err(error) => {
            if !set.batch.is_empty() {
                set.send().await;
            }
            return Err(error);
        }
    };
    if set.send().await == SinkFlow::ConsumerGone || set.resolve(set_index).await == SinkFlow::ConsumerGone {
        return Ok((SinkFlow::ConsumerGone, set.retained));
    }
    let retained = set.retained;
    Ok((close(set.sink, retained, end).await, retained))
}

// A generated read under named columns for `Connection::stream_bound`: one set, ending `ReadPastLimit` with no total
// when a document follows the `limit` kept.
pub(crate) async fn stream_page(
    mut read: Read<'_>,
    columns: &Columns,
    sink: &mut dyn ResultSink,
    limit: RowLimit,
) -> Result<(), DriverError> {
    let mut set = OpenSet::new(sink, columns);
    let kept = keep_up_to(&mut read, &mut set, limit).await?;
    drop(read);
    let end = kept.ok_or(DriverError::Cancelled)?;
    if set.send().await == SinkFlow::ConsumerGone || set.resolve(0).await == SinkFlow::ConsumerGone {
        return Err(DriverError::Cancelled);
    }
    let retained = set.retained;
    let total_rows = (end == Truncation::Complete).then_some(retained);
    match finish(set.sink, retained, total_rows, end).await {
        SinkFlow::Continue => Ok(()),
        SinkFlow::ConsumerGone => Err(DriverError::Cancelled),
    }
}

/// End a kept set: `RowLimitReached`, or `ByteLimitReached`, first when the result was cut.
async fn close(sink: &mut dyn ResultSink, retained: u64, end: Truncation) -> SinkFlow {
    match end {
        Truncation::Complete => finish(sink, retained, Some(retained), Truncation::Complete).await,
        cut => {
            let reached = match cut {
                Truncation::ByteLimit => ResultEvent::ByteLimitReached { retained },
                Truncation::Complete | Truncation::ServerStopped | Truncation::ReadPastLimit => {
                    ResultEvent::RowLimitReached { retained }
                }
            };
            if sink.accept(reached).await == SinkFlow::ConsumerGone {
                return SinkFlow::ConsumerGone;
            }
            finish(sink, retained, None, cut).await
        }
    }
}

/// Every document, a batch at a time. The columns are set before the
/// first row is written, so a document with a field outside them, which
/// a write between the export's two reads can bring, fails the read
/// rather than losing the field.
async fn every(
    mut read: Read<'_>,
    columns: Columns,
    sink: &mut dyn ResultSink,
) -> Result<(SinkFlow, u64), DriverError> {
    let found = matches!(columns, Columns::Discovered);
    let mut set = OpenSet::new(sink, &columns);
    while let Some(document) = read.next().await? {
        if set.learn(&document) && (set.started() || !found) {
            return Err(DriverError::Protocol(
                "a document gained a field while the export read it; export again".to_owned(),
            ));
        }
        if set.push(&document) && set.send().await == SinkFlow::ConsumerGone {
            return Ok((SinkFlow::ConsumerGone, set.retained));
        }
    }
    if set.send().await == SinkFlow::ConsumerGone {
        return Ok((SinkFlow::ConsumerGone, set.retained));
    }
    let retained = set.retained;
    Ok((
        finish(set.sink, retained, Some(retained), Truncation::Complete).await,
        retained,
    ))
}

async fn finish(sink: &mut dyn ResultSink, retained: u64, total_rows: Option<u64>, truncation: Truncation) -> SinkFlow {
    sink.accept(ResultEvent::ResultSetFinished {
        retained,
        total_rows,
        truncation,
    })
    .await
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use bson::doc;
    use tablepro_core::Value;

    use super::*;
    use crate::shell_command::NamedColumn;

    #[derive(Default)]
    struct Kept(Vec<ResultEvent>);

    #[async_trait]
    impl ResultSink for Kept {
        async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
            self.0.push(event);
            SinkFlow::Continue
        }
    }

    fn batches(events: &[ResultEvent]) -> Vec<Vec<Vec<Value>>> {
        events
            .iter()
            .filter_map(|event| match event {
                ResultEvent::Rows(batch) => Some(batch.rows().collect()),
                _ => None,
            })
            .collect()
    }

    // Three documents of 2 MiB: the first batch goes at its byte bound, long before 256 documents.
    #[tokio::test]
    async fn a_batch_of_large_documents_goes_at_its_byte_bound() {
        let mut kept = Kept::default();
        let mut set = OpenSet::new(&mut kept, &Columns::Named(vec![NamedColumn::field("s")]));
        let large = doc! { "s": "x".repeat(2 << 20) };

        for _ in 0..3 {
            set.learn(&large);
            if set.push(&large) {
                set.send().await;
            }
        }
        set.send().await;

        let sizes: Vec<usize> = batches(&kept.0).iter().map(Vec::len).collect();
        assert!(matches!(kept.0.first(), Some(ResultEvent::ResultSetStarted { .. })));
        assert_eq!(sizes, [2, 1]);
    }

    // A field the second document brings is a column the first document's row reads as null, as `Layout::row` gives.
    #[tokio::test]
    async fn a_field_found_after_the_first_row_widens_the_rows_before_it() {
        let mut kept = Kept::default();
        let mut set = OpenSet::new(&mut kept, &Columns::Discovered);
        let documents = [doc! { "a": 1_i32 }, doc! { "a": 2_i32, "b": "x" }];

        for document in &documents {
            set.learn(document);
            set.push(document);
        }
        set.send().await;

        let Some(ResultEvent::ResultSetStarted { columns }) = kept.0.first() else {
            panic!("the set did not start first: {:?}", kept.0);
        };
        let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
        assert_eq!(
            batches(&kept.0),
            [vec![
                vec![Value::Int32(1), Value::Null],
                vec![Value::Int32(2), Value::Text("x".to_owned())]
            ]]
        );
    }
}
