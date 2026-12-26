use std::sync::Arc;

use tablepro_core::{DriverError, LossPhase};
use tablepro_net::http::RequestStage;

use crate::cursor_reader::{CursorEntry, CursorReader};
use crate::endpoint::LibsqlEndpoint;
use crate::errors::result_cut_short;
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
        if let Some(baton) = self.baton.take() {
            close_later(self.endpoint.clone(), baton);
        }
    }
}

fn close_later(endpoint: Arc<LibsqlEndpoint>, baton: String) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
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

/// A cursor running on a stream, which gets its baton back only once the
/// answer was read to its end. Dropping one before that closes the stream:
/// hanging up stops the statement, and leaves its transaction and its lock
/// until the stream expires.
pub(crate) struct StreamCursor<'a> {
    stream: &'a mut HranaStream,
    reader: CursorReader,
}

impl StreamCursor<'_> {
    pub(crate) async fn entry(&mut self) -> Result<Option<CursorEntry>, DriverError> {
        match self.reader.entry().await {
            Ok(None) => {
                if let Some(baton) = self.reader.take_baton() {
                    self.stream.baton = Some(baton);
                }
                Ok(None)
            }
            Err(DriverError::ConnectionLost { during }) => Err(self.cut_off(during).await),
            entry => entry,
        }
    }

    /// Why the answer broke off. The server hangs up on a result it cannot
    /// write, and the stream is there as before. So a stream that still
    /// answers says no connection was lost.
    async fn cut_off(&mut self, during: LossPhase) -> DriverError {
        let lost = DriverError::ConnectionLost { during };
        let Some(baton) = self.reader.take_baton() else {
            return lost;
        };
        self.stream.baton = Some(baton);
        let bound = self.stream.endpoint.liveness().cancel_grace;
        let asking = self.stream.pipeline(&[StreamRequest::GetAutocommit]);
        match tokio::time::timeout(bound, asking).await {
            Ok(Ok(results)) if results.iter().all(|result| result.error.is_none()) => result_cut_short(),
            _ => lost,
        }
    }
}

impl Drop for StreamCursor<'_> {
    fn drop(&mut self) {
        if let Some(baton) = self.reader.take_baton() {
            close_later(self.stream.endpoint.clone(), baton);
        }
    }
}
