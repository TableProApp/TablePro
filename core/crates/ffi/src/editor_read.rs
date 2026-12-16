//! A read an administrative view runs on an editor session of its own, under the metadata deadline, so a server that
//! never answers ends the read with `driver.timeout` instead of holding the view.

use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    EditorSession, QueryResult, QueryResultSink, ResultEvent, ResultSink, RowLimit, RunEnd, RunOptions, SinkFlow,
    UserSql,
};
use tablepro_session::DefaultDeadlines;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::error::CoreError;

pub(crate) fn timed_out() -> CoreError {
    CoreError::failed("driver.timeout", "the statement ran past its deadline")
}

pub(crate) async fn answer(
    editor: &dyn EditorSession,
    statement: String,
    cancel: &CancellationToken,
) -> (Result<RunEnd, CoreError>, QueryResult) {
    let sink = SharedSink::default();
    let options = RunOptions::new(cancel.child_token())
        .with_row_limit(RowLimit::LARGEST)
        .with_deadline(Some(DefaultDeadlines::METADATA));
    let ran = editor
        .run(UserSql::new(statement), options, Box::new(sink.clone()))
        .await;
    let result = std::mem::take(&mut *sink.0.lock().await).into_result();
    (ran.map(|summary| summary.end).map_err(CoreError::from), result)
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
