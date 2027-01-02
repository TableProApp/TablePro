//! `Connection::stream_bound`, the generated bounded read the browse grid runs.
//! It streams rows into the sink in batches as they decode, finishes
//! `ReadPastLimit` when the result ran past the limit (no separate
//! `RowLimitReached`), and ends the read when the sink stops.

use async_trait::async_trait;
use tablepro_core::{DriverError, ResultEvent, ResultSink, RowLimit, SinkFlow, Truncation};

use crate::support::{TestFile, call, query, statement};

/// 3000 rows with no table to populate.
const SOURCE: &str = "SELECT * FROM range(3000)";

/// Records every event and, once it has taken `stop_after` row batches, stops the read.
#[derive(Default)]
struct Recorder {
    events: Vec<ResultEvent>,
    stop_after: Option<usize>,
}

#[async_trait]
impl ResultSink for Recorder {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        let is_rows = matches!(event, ResultEvent::Rows(_));
        self.events.push(event);
        if is_rows && self.stop_after.is_some_and(|limit| self.row_batches() >= limit) {
            return SinkFlow::ConsumerGone;
        }
        SinkFlow::Continue
    }
}

impl Recorder {
    fn stopping_after(batches: usize) -> Self {
        Self {
            stop_after: Some(batches),
            ..Self::default()
        }
    }

    fn row_batches(&self) -> usize {
        self.events
            .iter()
            .filter(|event| matches!(event, ResultEvent::Rows(_)))
            .count()
    }

    fn rows(&self) -> usize {
        self.events
            .iter()
            .filter_map(|event| match event {
                ResultEvent::Rows(batch) => Some(batch.clone().into_rows().len()),
                _ => None,
            })
            .sum()
    }

    fn started(&self) -> usize {
        self.events
            .iter()
            .filter(|event| matches!(event, ResultEvent::ResultSetStarted { .. }))
            .count()
    }

    fn truncations(&self) -> Vec<Truncation> {
        self.events
            .iter()
            .filter_map(|event| match event {
                ResultEvent::ResultSetFinished { truncation, .. } => Some(*truncation),
                _ => None,
            })
            .collect()
    }

    fn saw_row_limit(&self) -> bool {
        self.events
            .iter()
            .any(|event| matches!(event, ResultEvent::RowLimitReached { .. }))
    }
}

#[tokio::test]
async fn streams_the_whole_result_in_pages() {
    let file = TestFile::new();
    let connection = file.open().await;

    let mut sink = Recorder::default();
    connection
        .stream_bound(&statement(SOURCE), RowLimit::new(10_000).unwrap(), &mut sink, call())
        .await
        .unwrap();

    assert_eq!(sink.rows(), 3000);
    assert_eq!(sink.started(), 1);
    assert_eq!(sink.truncations(), vec![Truncation::Complete]);
    assert!(
        sink.row_batches() >= 2,
        "one batch, not streamed: {}",
        sink.row_batches()
    );
    assert!(!sink.saw_row_limit(), "stream_bound sends no RowLimitReached");
}

#[tokio::test]
async fn finishes_read_past_limit_without_a_row_limit_event() {
    let file = TestFile::new();
    let connection = file.open().await;

    let mut sink = Recorder::default();
    connection
        .stream_bound(&statement(SOURCE), RowLimit::new(100).unwrap(), &mut sink, call())
        .await
        .unwrap();

    assert_eq!(sink.rows(), 100);
    assert_eq!(sink.truncations(), vec![Truncation::ReadPastLimit]);
    assert!(!sink.saw_row_limit(), "stream_bound sends no RowLimitReached");
}

#[tokio::test]
async fn a_stopped_sink_ends_the_read_and_leaves_the_connection_usable() {
    let file = TestFile::new();
    let connection = file.open().await;

    let mut sink = Recorder::stopping_after(1);
    let result = connection
        .stream_bound(&statement(SOURCE), RowLimit::new(10_000).unwrap(), &mut sink, call())
        .await;

    assert!(matches!(result, Err(DriverError::Cancelled)), "{result:?}");
    assert_eq!(sink.row_batches(), 1, "rows kept coming after the sink stopped");

    // The pooled connection comes back clean for the next read.
    let after = query(connection.as_ref(), "SELECT 1").await;
    assert_eq!(after.row_count(), 1);
}

#[tokio::test]
async fn a_page_holds_one_statement() {
    let file = TestFile::new();
    let connection = file.open().await;

    let mut sink = Recorder::default();
    let read = connection
        .stream_bound(
            &statement("SELECT 1; SELECT 2"),
            RowLimit::new(100).unwrap(),
            &mut sink,
            call(),
        )
        .await;

    assert!(matches!(read, Err(DriverError::Protocol(_))), "{read:?}");
    assert_eq!(sink.started(), 0);
}
