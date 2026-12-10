//! `Connection::stream_bound`, the generated bounded read the browse grid runs.
//! It streams rows into the sink in batches as they decode, finishes
//! `ReadPastLimit` when the result ran past the limit (no separate
//! `RowLimitReached`), and ends the read when the sink stops.

use tablepro_core::{DriverError, ResultEvent, RowLimit, Truncation};

use crate::support::{CALL, EventSink, Events, connect, rows, start, statement, within};

/// 3000 rows with no table to populate.
const SOURCE: &str = "SELECT generate_series(1, 3000)";

fn row_batches(events: &Events) -> usize {
    events
        .all()
        .iter()
        .filter(|event| matches!(event, ResultEvent::Rows(_)))
        .count()
}

fn truncations(events: &Events) -> Vec<Truncation> {
    events
        .all()
        .iter()
        .filter_map(|event| match event {
            ResultEvent::ResultSetFinished { truncation, .. } => Some(*truncation),
            _ => None,
        })
        .collect()
}

fn saw_row_limit(events: &Events) -> bool {
    events
        .all()
        .iter()
        .any(|event| matches!(event, ResultEvent::RowLimitReached { .. }))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn streams_the_whole_result_in_pages() {
    let fixture = start().await;
    let connection = connect(&fixture, true).await;

    let events = Events::default();
    let mut sink = EventSink::new(&events);
    connection
        .stream_bound(
            &statement(SOURCE),
            RowLimit::new(10_000).unwrap(),
            &mut sink,
            within(CALL),
        )
        .await
        .expect("the read streamed");

    assert_eq!(events.rows().len(), 3000);
    assert_eq!(truncations(&events), vec![Truncation::Complete]);
    assert!(
        row_batches(&events) >= 2,
        "one batch, not streamed: {}",
        row_batches(&events)
    );
    assert!(!saw_row_limit(&events), "stream_bound sends no RowLimitReached");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn finishes_read_past_limit_without_a_row_limit_event() {
    let fixture = start().await;
    let connection = connect(&fixture, true).await;

    let events = Events::default();
    let mut sink = EventSink::new(&events);
    connection
        .stream_bound(&statement(SOURCE), RowLimit::new(100).unwrap(), &mut sink, within(CALL))
        .await
        .expect("the read streamed");

    assert_eq!(events.rows().len(), 100);
    assert_eq!(truncations(&events), vec![Truncation::ReadPastLimit]);
    assert!(!saw_row_limit(&events), "stream_bound sends no RowLimitReached");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_stopped_sink_ends_the_read_and_leaves_the_connection_usable() {
    let fixture = start().await;
    let connection = connect(&fixture, true).await;

    let events = Events::default();
    let mut sink = EventSink::new(&events).gone_after(1);
    let result = connection
        .stream_bound(
            &statement(SOURCE),
            RowLimit::new(10_000).unwrap(),
            &mut sink,
            within(CALL),
        )
        .await;

    assert!(matches!(result, Err(DriverError::Cancelled)), "{result:?}");
    assert_eq!(row_batches(&events), 1, "rows kept coming after the sink stopped");

    // The pooled connection comes back clean for the next read.
    assert_eq!(rows(connection.as_ref(), "SELECT 1").await.len(), 1);
}
