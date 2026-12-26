//! A read an administrative view runs on an editor session of its own, under the metadata deadline, so a server that
//! never answers ends the read as timed out instead of holding the view.

use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    DriverError, EditorSession, QueryResult, QueryResultSink, ResultEvent, ResultSink, RowLimit, RunEnd, RunOptions,
    SinkFlow, UserSql,
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::DefaultDeadlines;

/// How the statement ended, and the rows it answered with.
pub async fn answer(
    editor: &dyn EditorSession,
    statement: String,
    cancel: &CancellationToken,
) -> (Result<RunEnd, DriverError>, QueryResult) {
    let sink = SharedSink::default();
    let options = RunOptions::new(cancel.child_token())
        .with_row_limit(RowLimit::LARGEST)
        .with_deadline(Some(DefaultDeadlines::METADATA));
    let ran = editor
        .run(UserSql::new(statement), options, Box::new(sink.clone()))
        .await;
    let result = std::mem::take(&mut *sink.0.lock().await).into_result();
    (ran.map(|summary| summary.end), result)
}

// The run owns its sink, so the rows it took are read through a second handle.
#[derive(Clone, Default)]
struct SharedSink(Arc<Mutex<QueryResultSink>>);

#[async_trait]
impl ResultSink for SharedSink {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        self.0.lock().await.accept(event).await
    }
}
