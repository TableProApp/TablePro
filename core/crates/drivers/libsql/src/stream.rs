use std::sync::Arc;

use tablepro_core::DriverError;
use tablepro_net::http::RequestStage;

use crate::cursor_reader::{CursorEntry, CursorReader};
use crate::endpoint::LibsqlEndpoint;
use crate::hrana::{Batch, StreamRequest, StreamResult};

/// One stream on the server: a SQLite connection it keeps between two
/// requests, for ten seconds, under the baton its last answer gave.
///
/// The baton is out while a request is, so a request dropped half way or
/// failed leaves a stream that is over, which is what the server makes of
/// it too. Dropping a stream that is not closes it on the server, which
/// ends the transaction on it and frees its lock.
pub(crate) struct HranaStream {
    endpoint: Arc<LibsqlEndpoint>,
    baton: Option<String>,
}

impl HranaStream {
    /// Nothing is sent until the first request.
    pub(crate) fn new(endpoint: Arc<LibsqlEndpoint>) -> Self {
        Self { endpoint, baton: None }
    }

    pub(crate) fn endpoint(&self) -> &Arc<LibsqlEndpoint> {
        &self.endpoint
    }

    /// Whether the server still holds the stream for the next request.
    pub(crate) fn is_open(&self) -> bool {
        self.baton.is_some()
    }

    pub(crate) async fn pipeline(&mut self, requests: &[StreamRequest]) -> Result<Vec<StreamResult>, DriverError> {
        let baton = self.baton.take();
        let answer = self
            .endpoint
            .client()
            .pipeline(RequestStage::Statement, baton.as_deref(), requests)
            .await?;
        self.baton = answer.baton;
        if answer.results.len() < requests.len() {
            return Err(DriverError::Protocol(format!(
                "the server answered {} of {} requests",
                answer.results.len(),
                requests.len()
            )));
        }
        Ok(answer.results)
    }

    pub(crate) async fn cursor(&mut self, batch: &Batch) -> Result<StreamCursor<'_>, DriverError> {
        let baton = self.baton.take();
        let reader = self.endpoint.client().cursor(baton.as_deref(), batch).await?;
        Ok(StreamCursor { stream: self, reader })
    }

    /// Close the stream and wait for the server to have done it.
    pub(crate) async fn close(mut self) -> Result<(), DriverError> {
        if self.is_open() {
            self.pipeline(&[StreamRequest::Close]).await?;
        }
        Ok(())
    }
}

impl Drop for HranaStream {
    fn drop(&mut self) {
        let (Some(baton), Ok(runtime)) = (self.baton.take(), tokio::runtime::Handle::try_current()) else {
            return;
        };
        let endpoint = self.endpoint.clone();
        runtime.spawn(async move {
            let requests = [StreamRequest::Close];
            let closing = endpoint
                .client()
                .pipeline(RequestStage::Statement, Some(&baton), &requests);
            if !matches!(
                tokio::time::timeout(endpoint.liveness().close_timeout, closing).await,
                Ok(Ok(_))
            ) {
                tracing::debug!("a stream could not be closed; the server lets it expire");
            }
        });
    }
}

/// A cursor running on a stream, which gets its baton back only once the
/// answer was read to its end.
pub(crate) struct StreamCursor<'a> {
    stream: &'a mut HranaStream,
    reader: CursorReader,
}

impl StreamCursor<'_> {
    pub(crate) async fn entry(&mut self) -> Result<Option<CursorEntry>, DriverError> {
        let entry = self.reader.entry().await?;
        if entry.is_none() {
            self.stream.baton = self.reader.baton();
        }
        Ok(entry)
    }
}
